// Up to 5 transparent, always-on-top, click-through browser overlays.
// Config: one line per overlay: `url x y width height [opacity] [zoom]` (# = comment).
// Hotkeys: Ctrl+Alt+H hide/show, Ctrl+Alt+E edit mode (borders, move/resize, saves on exit).
// In edit mode, on the last clicked overlay: Ctrl+Alt+Up/Down opacity, Ctrl+Alt+=/- zoom.
use global_hotkey::{
  hotkey::{Code, HotKey, Modifiers},
  GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
};
use tao::{
  dpi::{LogicalPosition, LogicalSize},
  event::{Event, WindowEvent},
  event_loop::{ControlFlow, EventLoopBuilder},
  window::{Window, WindowBuilder},
};
use wry::{WebContext, WebView, WebViewBuilder};

const MAX: usize = 5;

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
    if line.is_empty() || line.starts_with('#') {
      continue;
    }
    let ln = i + 1;
    let p: Vec<&str> = line.split_whitespace().collect();
    if !(5..=7).contains(&p.len()) {
      return Err(format!("line {ln}: expected `url x y width height [opacity] [zoom]`"));
    }
    if !(p[0].starts_with("http://") || p[0].starts_with("https://") || p[0].starts_with("file://")) {
      return Err(format!("line {ln}: url must start with http://, https:// or file://"));
    }
    let num = |j: usize, def: f64| -> Result<f64, String> {
      p.get(j).map_or(Ok(def), |v| {
        v.parse().ok().filter(|f: &f64| f.is_finite()).ok_or(format!("line {ln}: bad number `{v}`"))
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
    if c.w <= 0.0 || c.h <= 0.0 {
      return Err(format!("line {ln}: width and height must be > 0"));
    }
    if !(0.1..=1.0).contains(&c.opacity) {
      return Err(format!("line {ln}: opacity must be 0.1 to 1"));
    }
    if !(0.25..=5.0).contains(&c.zoom) {
      return Err(format!("line {ln}: zoom must be 0.25 to 5"));
    }
    out.push(c);
  }
  if out.is_empty() {
    return Err("no overlays in config".into());
  }
  if out.len() > MAX {
    return Err(format!("max {MAX} overlays, got {}", out.len()));
  }
  Ok(out)
}

fn save(path: &str, overlays: &[Overlay]) -> std::io::Result<()> {
  let mut s = String::from("# url x y width height [opacity] [zoom]   (max 5)\n");
  for o in overlays {
    let c = &o.cfg;
    s += &format!("{} {:.0} {:.0} {:.0} {:.0} {:.2} {:.2}\n", c.url, c.x, c.y, c.w, c.h, c.opacity, c.zoom);
  }
  std::fs::write(path, s)
}

fn opacity_js(o: f64) -> String {
  format!("document.documentElement.style.opacity='{o}'")
}

fn main() {
  let path = std::env::args().nth(1).unwrap_or_else(|| "overlays.txt".into());
  let cfgs = std::fs::read_to_string(&path)
    .map_err(|e| format!("{path}: {e}"))
    .and_then(|t| parse(&t))
    .unwrap_or_else(|e| {
      eprintln!("error: {e}");
      std::process::exit(1);
    });

  let event_loop = EventLoopBuilder::<u32>::with_user_event().build();

  // Global hotkeys wake the event loop via a user event: no polling, ~0% CPU idle.
  let mods = Some(Modifiers::CONTROL | Modifiers::ALT);
  let k_hide = HotKey::new(mods, Code::KeyH);
  let k_edit = HotKey::new(mods, Code::KeyE);
  let k_op_up = HotKey::new(mods, Code::ArrowUp);
  let k_op_dn = HotKey::new(mods, Code::ArrowDown);
  let k_zm_up = HotKey::new(mods, Code::Equal);
  let k_zm_dn = HotKey::new(mods, Code::Minus);
  let edit_keys = [k_op_up, k_op_dn, k_zm_up, k_zm_dn];
  let hk = GlobalHotKeyManager::new().unwrap_or_else(|e| {
    eprintln!("error: hotkeys: {e}");
    std::process::exit(1);
  });
  if let Err(e) = hk.register_all(&[k_hide, k_edit]) {
    eprintln!("error: cannot register Ctrl+Alt+H / Ctrl+Alt+E (in use by another app?): {e}");
    std::process::exit(1);
  }
  let proxy = event_loop.create_proxy();
  GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
    if e.state == HotKeyState::Pressed {
      let _ = proxy.send_event(e.id);
    }
  }));

  // One shared context = one shared browser process for all overlays.
  let mut ctx = WebContext::default();
  let mut overlays = Vec::new();

  for (i, cfg) in cfgs.into_iter().enumerate() {
    let wb = WindowBuilder::new()
      .with_title(format!("overlay {}", i + 1))
      .with_decorations(false)
      .with_transparent(true)
      .with_always_on_top(true)
      .with_resizable(false)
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
    let window = wb.build(&event_loop).expect("window");
    let _ = window.set_ignore_cursor_events(true); // click-through

    let b = WebViewBuilder::new_with_web_context(&mut ctx)
      .with_url(&cfg.url)
      .with_transparent(true)
      .with_autoplay(true)
      .with_devtools(false)
      .with_initialization_script(format!(
        "addEventListener('DOMContentLoaded',()=>{{{}}})",
        opacity_js(cfg.opacity)
      ));
    #[cfg(windows)]
    let b = {
      use wry::WebViewBuilderExtWindows;
      // wry defaults + autoplay, plus one renderer process for all pages (big RAM saver).
      b.with_additional_browser_args(
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
         --autoplay-policy=no-user-gesture-required --renderer-process-limit=1",
      )
    };
    #[cfg(not(target_os = "linux"))]
    let wv = b.build(&window);
    #[cfg(target_os = "linux")]
    let wv = {
      use tao::platform::unix::WindowExtUnix;
      use wry::WebViewBuilderExtUnix;
      b.build_gtk(window.default_vbox().expect("vbox"))
    };
    let webview = wv.unwrap_or_else(|e| {
      eprintln!("error: webview for {}: {e}", cfg.url);
      std::process::exit(1);
    });
    let _ = webview.zoom(cfg.zoom);
    overlays.push(Overlay { cfg, window, webview });
  }

  println!(
    "{} overlay(s) running.\n  Ctrl+Alt+H  hide/show\n  Ctrl+Alt+E  edit mode (drag/resize, saves on exit)\n  \
     edit mode: Ctrl+Alt+Up/Down opacity, Ctrl+Alt+=/- zoom (last clicked overlay)\n\
     Close this window or press Ctrl+C to quit.",
    overlays.len()
  );

  let mut visible = true;
  let mut edit = false;
  let mut sel = 0usize;

  event_loop.run(move |event, _, flow| {
    *flow = ControlFlow::Wait;
    match event {
      Event::WindowEvent { window_id, event: WindowEvent::Focused(true), .. } => {
        if let Some(i) = overlays.iter().position(|o| o.window.id() == window_id) {
          sel = i;
        }
      }
      Event::UserEvent(id) if id == k_hide.id() => {
        visible = !visible;
        for o in &overlays {
          o.window.set_visible(visible);
        }
      }
      Event::UserEvent(id) if id == k_edit.id() => {
        edit = !edit;
        let r = if edit { hk.register_all(&edit_keys) } else { hk.unregister_all(&edit_keys) };
        if let Err(e) = r {
          eprintln!("warning: opacity/zoom hotkeys: {e}");
        }
        for o in &mut overlays {
          let w = &o.window;
          if !edit {
            // Read where the user dragged/resized it, then drop the frame and pin the content there.
            let sf = w.scale_factor();
            if let Ok(p) = w.inner_position() {
              let p = p.to_logical::<f64>(sf);
              (o.cfg.x, o.cfg.y) = (p.x, p.y);
            }
            let s = w.inner_size().to_logical::<f64>(sf);
            (o.cfg.w, o.cfg.h) = (s.width, s.height);
          }
          w.set_decorations(edit);
          w.set_resizable(edit);
          let _ = w.set_ignore_cursor_events(!edit);
          if !edit {
            w.set_outer_position(LogicalPosition::new(o.cfg.x, o.cfg.y));
            w.set_inner_size(LogicalSize::new(o.cfg.w, o.cfg.h));
          }
          w.set_visible(edit || visible);
        }
        if !edit {
          match save(&path, &overlays) {
            Ok(()) => println!("saved {path}"),
            Err(e) => eprintln!("error: saving {path}: {e}"),
          }
        }
      }
      Event::UserEvent(id) if edit => {
        let o = &mut overlays[sel];
        if id == k_op_up.id() || id == k_op_dn.id() {
          let d = if id == k_op_up.id() { 0.1 } else { -0.1 };
          o.cfg.opacity = (o.cfg.opacity + d).clamp(0.1, 1.0);
          let _ = o.webview.evaluate_script(&opacity_js(o.cfg.opacity));
        } else if id == k_zm_up.id() || id == k_zm_dn.id() {
          let d = if id == k_zm_up.id() { 0.1 } else { -0.1 };
          o.cfg.zoom = (o.cfg.zoom + d).clamp(0.25, 5.0);
          let _ = o.webview.zoom(o.cfg.zoom);
        }
      }
      _ => {}
    }
  });
}
