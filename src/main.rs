// Up to 5 transparent, always-on-top, click-through browser overlays, with a tray icon and settings window.
// Config: one line per overlay: `url x y width height [opacity] [zoom]` (# = comment).
#![cfg_attr(windows, windows_subsystem = "windows")]

use global_hotkey::{
  hotkey::HotKey,
  GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
};
use std::path::PathBuf;
use tao::{
  dpi::{LogicalPosition, LogicalSize, PhysicalPosition},
  event::{Event, StartCause, WindowEvent},
  event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget},
  window::{Window, WindowBuilder},
};
use tray_icon::{
  menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem},
  MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
};
use wry::{PageLoadEvent, WebContext, WebView, WebViewBuilder};

const MAX: usize = 5;
const SETTINGS_HTML: &str = include_str!("settings.html");

enum Ev {
  Hotkey(u32),
  Menu(MenuId),
  TrayClick,
  Ipc(String),
  Loaded(usize),
}

#[derive(Clone, PartialEq)]
struct Cfg {
  url: String,
  x: f64,
  y: f64,
  w: f64,
  h: f64,
  opacity: f64,
  zoom: f64,
}

struct Overlay {
  cfg: Cfg,
  window: Window,
  webview: WebView,
}

fn parse(text: &str) -> Result<Vec<Cfg>, String> {
  let mut out = Vec::new();
  for (i, line) in text.lines().enumerate() {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with("hotkey ") {
      continue;
    }
    let ln = i + 1;
    let p: Vec<&str> = line.split_whitespace().collect();
    if !(5..=7).contains(&p.len()) {
      return Err(format!("line {ln}: expected `url x y width height [opacity] [zoom]`"));
    }
    if !(p[0].starts_with("http://")
      || p[0].starts_with("https://")
      || p[0].starts_with("file://")
      || p[0] == "about:blank")
    {
      return Err(format!("source {}: URL must start with http://, https:// or file://", out.len() + 1));
    }
    let num = |j: usize, def: f64| -> Result<f64, String> {
      p.get(j).map_or(Ok(def), |v| {
        v.parse().ok().filter(|f: &f64| f.is_finite()).ok_or(format!("source {}: bad number `{v}`", out.len() + 1))
      })
    };
    let c = Cfg {
      url: p[0].to_string(),
      x: num(1, 0.0)?,
      y: num(2, 0.0)?,
      w: num(3, 0.0)?,
      h: num(4, 0.0)?,
      opacity: num(5, 1.0)?,
      zoom: num(6, 1.0)?,
    };
    let n = out.len() + 1;
    if c.w < 1.0 || c.h < 1.0 {
      return Err(format!("source {n}: width and height must be at least 1"));
    }
    if !(0.1..=1.0).contains(&c.opacity) {
      return Err(format!("source {n}: opacity must be 0.1 to 1"));
    }
    if !(0.25..=5.0).contains(&c.zoom) {
      return Err(format!("source {n}: zoom must be 0.25 to 5"));
    }
    out.push(c);
  }
  if out.len() > MAX {
    return Err(format!("max {MAX} sources, got {}", out.len()));
  }
  Ok(out)
}

const DEFAULT_HOTKEY: &str = "Ctrl+Alt+H";

fn hotkey_line(text: &str) -> Option<String> {
  text.lines().find_map(|l| l.trim().strip_prefix("hotkey ").map(|h| h.trim().to_string()))
}

fn cfg_text(overlays: &[Overlay], hotkey: &str) -> String {
  let mut s = format!("# url x y width height [opacity] [zoom]   (max 5)\nhotkey {hotkey}\n");
  for o in overlays {
    let c = &o.cfg;
    s += &format!("{} {:.0} {:.0} {:.0} {:.0} {:.2} {:.2}\n", c.url, c.x, c.y, c.w, c.h, c.opacity, c.zoom);
  }
  s
}

/// JS string literal (safe to embed in a script).
fn js_str(s: &str) -> String {
  let mut o = String::from("\"");
  for ch in s.chars() {
    match ch {
      '"' => o += "\\\"",
      '\\' => o += "\\\\",
      '\n' => o += "\\n",
      '\r' => o += "\\r",
      '<' => o += "\\u003c",
      '\u{2028}' => o += "\\u2028",
      '\u{2029}' => o += "\\u2029",
      c => o.push(c),
    }
  }
  o + "\""
}

/// Opacity, plus a tint in move mode so transparent sources are easy to see.
fn style_js(opacity: f64, edit: bool) -> String {
  let bg = if edit { "rgba(160,60,200,.35)" } else { "" };
  format!("(d=>{{if(d){{d.style.opacity='{opacity}';d.style.background='{bg}'}}}})(document.documentElement)")
}

fn app_dir() -> PathBuf {
  let base = std::env::var_os("APPDATA")
    .or_else(|| std::env::var_os("XDG_CONFIG_HOME"))
    .map(PathBuf::from)
    .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    .unwrap_or_else(|| PathBuf::from("."));
  base.join("ChairioBSO")
}

/// "Start with Windows": a per-user Run registry entry. None = not supported on this OS.
#[cfg(windows)]
mod autostart {
  use windows_sys::Win32::{Foundation::ERROR_FILE_NOT_FOUND, System::Registry::*};
  const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
  const NAME: &str = "ChairioBSO";
  fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
  }
  pub fn get() -> Option<bool> {
    let r = unsafe {
      RegGetValueW(
        HKEY_CURRENT_USER,
        w(KEY).as_ptr(),
        w(NAME).as_ptr(),
        RRF_RT_REG_SZ,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        std::ptr::null_mut(),
      )
    };
    Some(r == 0)
  }
  pub fn set(on: bool) -> Result<(), String> {
    let r = if on {
      let exe = std::env::current_exe().map_err(|e| e.to_string())?;
      let cmd = w(&format!("\"{}\" --autostart", exe.display()));
      unsafe {
        RegSetKeyValueW(
          HKEY_CURRENT_USER,
          w(KEY).as_ptr(),
          w(NAME).as_ptr(),
          REG_SZ,
          cmd.as_ptr().cast(),
          (cmd.len() * 2) as u32,
        )
      }
    } else {
      match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, w(KEY).as_ptr(), w(NAME).as_ptr()) } {
        ERROR_FILE_NOT_FOUND => 0,
        r => r,
      }
    };
    if r == 0 { Ok(()) } else { Err(format!("start with Windows: registry error {r}")) }
  }
}
#[cfg(not(windows))]
mod autostart {
  pub fn get() -> Option<bool> {
    None
  }
  pub fn set(_: bool) -> Result<(), String> {
    Err("start with Windows is only available on Windows".into())
  }
}

fn builder(ctx: &mut WebContext) -> WebViewBuilder<'_> {
  let b = WebViewBuilder::new_with_web_context(ctx).with_autoplay(true).with_devtools(false);
  #[cfg(windows)]
  let b = {
    use wry::WebViewBuilderExtWindows;
    // wry defaults + autoplay, plus one renderer process for all pages (big RAM saver).
    b.with_additional_browser_args(
      "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
       --autoplay-policy=no-user-gesture-required --renderer-process-limit=1",
    )
  };
  b
}

fn build(b: WebViewBuilder, window: &Window) -> wry::Result<WebView> {
  #[cfg(not(target_os = "linux"))]
  return b.build(window);
  #[cfg(target_os = "linux")]
  {
    use tao::platform::unix::WindowExtUnix;
    use wry::WebViewBuilderExtUnix;
    b.build_gtk(window.default_vbox().expect("vbox"))
  }
}

fn make_overlay(
  target: &EventLoopWindowTarget<Ev>,
  ctx: &mut WebContext,
  proxy: &EventLoopProxy<Ev>,
  i: usize,
  cfg: Cfg,
  visible: bool,
) -> Result<Overlay, String> {
  let wb = WindowBuilder::new()
    .with_title(format!("source {}", i + 1))
    .with_decorations(false)
    .with_transparent(true)
    .with_always_on_top(true)
    .with_resizable(false)
    .with_visible(visible)
    .with_position(LogicalPosition::new(cfg.x, cfg.y))
    .with_inner_size(LogicalSize::new(cfg.w, cfg.h));
  #[cfg(any(windows, target_os = "linux"))]
  let wb = {
    #[cfg(windows)]
    use tao::platform::windows::WindowBuilderExtWindows;
    #[cfg(target_os = "linux")]
    use tao::platform::unix::WindowBuilderExtUnix;
    wb.with_skip_taskbar(true)
  };
  // The default shadow frame shows as a thin white border around transparent windows.
  #[cfg(windows)]
  let wb = {
    use tao::platform::windows::WindowBuilderExtWindows;
    wb.with_undecorated_shadow(false)
  };
  let window = wb.build(target).map_err(|e| format!("window: {e}"))?;
  if visible {
    let _ = window.set_ignore_cursor_events(true); // click-through (Linux: only once shown)
  }
  let p = proxy.clone();
  let b = builder(ctx)
    .with_url(&cfg.url)
    .with_transparent(true)
    .with_on_page_load_handler(move |ev, _| {
      if matches!(ev, PageLoadEvent::Finished) {
        let _ = p.send_event(Ev::Loaded(i));
      }
    });
  let webview = build(b, &window).map_err(|e| format!("source {}: {e}", i + 1))?;
  let _ = webview.zoom(cfg.zoom);
  Ok(Overlay { cfg, window, webview })
}

/// Put the frameless content area exactly at cfg x/y/w/h.
fn place(o: &Overlay, edit: bool) {
  let w = &o.window;
  let sf = w.scale_factor();
  w.set_inner_size(LogicalSize::new(o.cfg.w, o.cfg.h));
  let p: PhysicalPosition<f64> = LogicalPosition::new(o.cfg.x, o.cfg.y).to_physical(sf);
  let (dx, dy) = match (edit, w.inner_position(), w.outer_position()) {
    (true, Ok(i), Ok(o)) => ((i.x - o.x) as f64, (i.y - o.y) as f64),
    _ => (0.0, 0.0),
  };
  w.set_outer_position(PhysicalPosition::new(p.x - dx, p.y - dy));
}

fn tray_icon_image() -> tray_icon::Icon {
  const S: u32 = 32;
  let mut rgba = Vec::with_capacity((S * S * 4) as usize);
  for y in 0..S {
    for x in 0..S {
      let (dx, dy) = (x as f32 - 15.5, y as f32 - 15.5);
      let d = (dx * dx + dy * dy).sqrt();
      let a = if d < 14.0 { 255 } else { 0 };
      let ring = d > 9.0;
      rgba.extend_from_slice(&if ring { [160, 60, 200, a] } else { [240, 240, 255, a] });
    }
  }
  tray_icon::Icon::from_rgba(rgba, S, S).expect("icon")
}

fn main() {
  let dir = app_dir();
  let _ = std::fs::create_dir_all(&dir);
  // Launched at login: start with overlays hidden (show them with the hotkey or tray menu).
  let launched_at_login = std::env::args().any(|a| a == "--autostart");
  if launched_at_login && autostart::get() == Some(true) {
    let _ = autostart::set(true); // refresh the stored exe path in case the exe was moved
  }
  let path = std::env::args()
    .skip(1)
    .find(|a| !a.starts_with("--"))
    .map(PathBuf::from)
    .unwrap_or_else(|| dir.join("overlays.txt"));
  let text = std::fs::read_to_string(&path).unwrap_or_default(); // missing = first run
  let (cfgs, start_err) = match parse(&text) {
    Ok(c) => (c, None),
    Err(e) => (Vec::new(), Some(format!("{}: {e}", path.display()))),
  };
  let mut hk_str = hotkey_line(&text).unwrap_or_else(|| DEFAULT_HOTKEY.into());

  let event_loop = EventLoopBuilder::<Ev>::with_user_event().build();
  let proxy = event_loop.create_proxy();

  // All OS events (hotkey, tray, menu) wake the loop via user events: no polling, ~0% CPU idle.
  let p = proxy.clone();
  GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
    if e.state == HotKeyState::Pressed {
      let _ = p.send_event(Ev::Hotkey(e.id));
    }
  }));
  let p = proxy.clone();
  MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
    let _ = p.send_event(Ev::Menu(e.id));
  })));
  let p = proxy.clone();
  TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
      let _ = p.send_event(Ev::TrayClick);
    }
  }));

  let hk = GlobalHotKeyManager::new().ok();
  let mut start_errs: Vec<String> = start_err.into_iter().collect();
  let mut k_hide = match hk_str.parse::<HotKey>() {
    Ok(k) if hk.as_ref().is_some_and(|m| m.register(k).is_ok()) => Some(k),
    _ => {
      start_errs.push(format!("hotkey {hk_str} could not be registered (in use?). Pick another in Settings."));
      None
    }
  };
  let hide_label = |visible: bool, k: Option<&str>| {
    let t = if visible { "Hide overlays" } else { "Show overlays" };
    k.map_or(t.to_string(), |k| format!("{t}\t{k}"))
  };

  let m_settings = MenuItem::new("Settings", true, None);
  let mut visible = !launched_at_login;
  let m_hide = MenuItem::new(hide_label(visible, k_hide.map(|_| hk_str.as_str())), true, None);
  let m_edit = CheckMenuItem::new("Move / resize overlays", true, false, None);
  let m_quit = MenuItem::new("Quit", true, None);
  let menu = Menu::new();
  let _ = menu.append_items(&[&m_settings, &m_hide, &m_edit, &PredefinedMenuItem::separator(), &m_quit]);
  let mut menu = Some(menu);
  let mut tray = None;

  // One shared context (data folder in app dir, never next to the exe) = one shared browser process.
  let mut ctx = WebContext::new(Some(dir.join("webview")));
  let mut overlays: Vec<Overlay> = Vec::new();
  let mut settings: Option<(Window, WebView)> = None;
  let mut pending = cfgs;
  let mut errors = start_errs;
  let mut edit = false;

  event_loop.run(move |event, target, flow| {
    *flow = ControlFlow::Wait;
    let ui = |s: &Option<(Window, WebView)>, js: &str| {
      if let Some((_, wv)) = s {
        let _ = wv.evaluate_script(js);
      }
    };
    let mut open_settings = false;
    let mut apply: Option<Vec<Cfg>> = None;
    let mut toggle_edit = false;
    let mut vis_changed = false;

    match event {
      Event::NewEvents(StartCause::Init) => {
        tray = TrayIconBuilder::new()
          .with_menu(Box::new(menu.take().unwrap()))
          .with_menu_on_left_click(false)
          .with_tooltip("ChairioBSO overlays")
          .with_icon(tray_icon_image())
          .build()
          .map_err(|e| errors.push(format!("tray icon: {e}")))
          .ok();
        // No sources yet, bad config or no tray: open settings so the user always sees something.
        open_settings = (pending.is_empty() && !launched_at_login) || !errors.is_empty() || tray.is_none();
        apply = Some(std::mem::take(&mut pending));
      }
      Event::UserEvent(Ev::TrayClick) => open_settings = true,
      Event::UserEvent(Ev::Menu(id)) if id == *m_settings.id() => open_settings = true,
      Event::UserEvent(Ev::Menu(id)) if id == *m_edit.id() => toggle_edit = true,
      Event::UserEvent(Ev::Menu(id)) if id == *m_quit.id() => {
        let _ = std::fs::write(&path, cfg_text(&overlays, &hk_str));
        *flow = ControlFlow::Exit;
      }
      Event::UserEvent(Ev::Menu(id)) if id == *m_hide.id() => vis_changed = true,
      Event::UserEvent(Ev::Hotkey(id)) if k_hide.is_some_and(|k| k.id() == id) => vis_changed = true,
      Event::UserEvent(Ev::Ipc(msg)) => {
        if msg == "edit" {
          toggle_edit = true;
        } else if let Some(on) = msg.strip_prefix("autostart\n") {
          if let Err(e) = autostart::set(on == "1") {
            errors.push(e);
          }
          ui(&settings, &format!("setAutostart({})", autostart::get().map_or("null".into(), |b| b.to_string())));
        } else if let Some(new_str) = msg.strip_prefix("hotkey\n") {
          let new_str = new_str.trim().to_string();
          let res = match (new_str.parse::<HotKey>(), &hk) {
            (Err(e), _) => Err(format!("hotkey {new_str}: {e}")),
            (_, None) => Err("hotkeys are not available on this system".into()),
            (Ok(new), Some(m)) => {
              if let Some(old) = k_hide {
                let _ = m.unregister(old);
              }
              match m.register(new) {
                Ok(()) => {
                  k_hide = Some(new);
                  hk_str = new_str;
                  Ok(())
                }
                Err(e) => {
                  if let Some(old) = k_hide {
                    let _ = m.register(old);
                  }
                  Err(format!("hotkey {new_str} is in use by another app: {e}"))
                }
              }
            }
          };
          match res {
            Ok(()) => {
              m_hide.set_text(hide_label(visible, Some(&hk_str)));
              if let Err(e) = std::fs::write(&path, cfg_text(&overlays, &hk_str)) {
                errors.push(format!("saving {}: {e}", path.display()));
              }
            }
            Err(e) => errors.push(e),
          }
          ui(&settings, &format!("setHotkey({})", js_str(k_hide.map_or("", |_| hk_str.as_str()))));
        } else if let Some(text) = msg.strip_prefix("set\n") {
          match parse(text) {
            Ok(c) => apply = Some(c),
            Err(e) => ui(&settings, &format!("err({})", js_str(&e))),
          }
        }
      }
      Event::UserEvent(Ev::Loaded(i)) => {
        if let Some(o) = overlays.get(i) {
          let _ = o.webview.evaluate_script(&style_js(o.cfg.opacity, edit));
        }
      }
      Event::WindowEvent { window_id, event, .. } => {
        if settings.as_ref().is_some_and(|(w, _)| w.id() == window_id) {
          if event == WindowEvent::CloseRequested {
            settings = None; // frees the settings page entirely
            if tray.is_none() {
              *flow = ControlFlow::Exit; // no tray = settings window is the only way out
            }
          }
        } else if edit && matches!(event, WindowEvent::Moved(_) | WindowEvent::Resized(_)) {
          // User is dragging/resizing: track it live and mirror it into the settings window.
          if let Some(o) = overlays.iter_mut().find(|o| o.window.id() == window_id) {
            let sf = o.window.scale_factor();
            if let Ok(p) = o.window.inner_position() {
              let p = p.to_logical::<f64>(sf);
              (o.cfg.x, o.cfg.y) = (p.x, p.y);
            }
            let s = o.window.inner_size().to_logical::<f64>(sf);
            (o.cfg.w, o.cfg.h) = (s.width, s.height);
            ui(&settings, &format!("load({})", js_str(&cfg_text(&overlays, &hk_str))));
          }
        }
      }
      _ => {}
    }

    if vis_changed {
      visible = !visible;
      for o in &overlays {
        o.window.set_visible(visible || edit);
        if visible || edit {
          let _ = o.window.set_ignore_cursor_events(!edit);
        }
      }
      m_hide.set_text(hide_label(visible, k_hide.map(|_| hk_str.as_str())));
    }

    if let Some(new) = apply {
      let n = new.len();
      for (i, c) in new.into_iter().enumerate() {
        if let Some(o) = overlays.get_mut(i) {
          let old = std::mem::replace(&mut o.cfg, c);
          let c = &o.cfg;
          if old.url != c.url {
            let _ = o.webview.load_url(&c.url);
          }
          if (old.x, old.y, old.w, old.h) != (c.x, c.y, c.w, c.h) {
            place(o, edit);
          }
          if old.opacity != c.opacity {
            let _ = o.webview.evaluate_script(&style_js(c.opacity, edit));
          }
          if old.zoom != c.zoom {
            let _ = o.webview.zoom(c.zoom);
          }
        } else {
          match make_overlay(target, &mut ctx, &proxy, i, c, visible || edit) {
            Ok(o) => {
              if edit {
                o.window.set_decorations(true);
                o.window.set_resizable(true);
                let _ = o.window.set_ignore_cursor_events(false);
                place(&o, true);
              }
              overlays.push(o)
            }
            Err(e) => errors.push(e),
          }
        }
      }
      overlays.truncate(n);
      if let Err(e) = std::fs::write(&path, cfg_text(&overlays, &hk_str)) {
        errors.push(format!("saving {}: {e}", path.display()));
      }
    }

    if toggle_edit {
      edit = !edit;
      m_edit.set_checked(edit);
      for o in &overlays {
        let w = &o.window;
        w.set_decorations(edit);
        w.set_resizable(edit);
        w.set_visible(visible || edit);
        if visible || edit {
          let _ = w.set_ignore_cursor_events(!edit);
        }
        place(o, edit); // keep the content area where it was, frame or no frame
        let _ = o.webview.evaluate_script(&style_js(o.cfg.opacity, edit));
      }
      if !edit {
        let _ = std::fs::write(&path, cfg_text(&overlays, &hk_str));
      }
      ui(&settings, &format!("setEdit({edit})"));
    }

    if open_settings {
      if let Some((w, _)) = &settings {
        w.set_minimized(false);
        w.set_focus();
      } else {
        let built = WindowBuilder::new()
          .with_title("ChairioBSO settings")
          .with_inner_size(LogicalSize::new(720.0, 380.0))
          .build(target)
          .map_err(|e| e.to_string())
          .and_then(|w| {
            let p = proxy.clone();
            let b = builder(&mut ctx)
              .with_html(SETTINGS_HTML)
              .with_initialization_script(format!(
                "addEventListener('DOMContentLoaded',()=>{{load({});setEdit({edit});setHotkey({});setAutostart({})}})",
                js_str(&cfg_text(&overlays, &hk_str)),
                js_str(k_hide.map_or("", |_| hk_str.as_str())),
                autostart::get().map_or("null".into(), |b| b.to_string())
              ))
              .with_ipc_handler(move |req| {
                let _ = p.send_event(Ev::Ipc(req.into_body()));
              });
            build(b, &w).map(|wv| (w, wv)).map_err(|e| e.to_string())
          });
        match built {
          Ok(s) => settings = Some(s),
          Err(e) => errors.push(format!("settings window: {e}")),
        }
      }
    }

    if settings.is_some() && !errors.is_empty() {
      ui(&settings, &format!("err({})", js_str(&errors.join(" | "))));
      errors.clear();
    }
  });
}
