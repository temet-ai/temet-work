//! Runs the app on the daemon with no window and does what a person would: each line of standard
//! input is a click, a key, text or a scroll, and after each the page is written as a PNG. Run it
//! with `cargo run --example drive --features shots -- PNG`. What is clicked is really done.

use std::io::{BufRead, Write};
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyWindowHandle, Bounds, HeadlessAppContext, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, ScrollDelta, ScrollEvent,
    TouchPhase, WindowBounds, point, px, size,
};
use temet_work_app::assets::{self, Assets};
use temet_work_app::windows::{self, Ground};
use temet_work_app::{launch, theme};

const HELP: &str = "click X Y | double X Y | hover X Y | drag X Y X Y | scroll X Y LINES | key KEY | type TEXT | wait MS";

fn send(cx: &mut HeadlessAppContext, w: AnyWindowHandle, e: PlatformInput) -> gpui::Result<()> {
    cx.update_window(w, |_, window, cx| {
        window.dispatch_event(e, cx);
    })
}

fn hover(
    cx: &mut HeadlessAppContext,
    w: AnyWindowHandle,
    at: Point<Pixels>,
    held: bool,
) -> gpui::Result<()> {
    let event = MouseMoveEvent {
        position: at,
        pressed_button: held.then_some(MouseButton::Left),
        modifiers: Modifiers::default(),
    };
    send(cx, w, PlatformInput::MouseMove(event))?;
    pass(cx, w, 50)
}

fn press(
    cx: &mut HeadlessAppContext,
    w: AnyWindowHandle,
    at: Point<Pixels>,
    click_count: usize,
) -> gpui::Result<()> {
    let event = MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::default(),
        click_count,
        first_mouse: false,
    };
    send(cx, w, PlatformInput::MouseDown(event))
}

fn release(
    cx: &mut HeadlessAppContext,
    w: AnyWindowHandle,
    at: Point<Pixels>,
    click_count: usize,
) -> gpui::Result<()> {
    let event = MouseUpEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::default(),
        click_count,
    };
    send(cx, w, PlatformInput::MouseUp(event))
}

/// Lets `ms` go by, for the daemon's answers and the movements, drawing as the window would.
fn pass(cx: &mut HeadlessAppContext, w: AnyWindowHandle, ms: u64) -> gpui::Result<()> {
    const FRAME: Duration = Duration::from_millis(16);
    for _ in 0..=ms / 16 {
        std::thread::sleep(FRAME);
        cx.advance_clock(FRAME);
        cx.run_until_parked();
        cx.update_window(w, |_, window, cx| window.draw(cx).clear(cx))?;
    }
    Ok(())
}

fn act(cx: &mut HeadlessAppContext, w: AnyWindowHandle, line: &str) -> gpui::Result<()> {
    let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
    let n: Vec<f32> = rest.split(' ').filter_map(|v| v.parse().ok()).collect();
    let at = |i: usize| point(px(n[i]), px(n[i + 1]));
    match (verb, n.len()) {
        ("click" | "double", 2) => {
            hover(cx, w, at(0), false)?;
            for count in 1..=if verb == "double" { 2 } else { 1 } {
                press(cx, w, at(0), count)?;
                release(cx, w, at(0), count)?;
            }
        }
        ("hover", 2) => hover(cx, w, at(0), false)?,
        ("drag", 4) => {
            hover(cx, w, at(0), false)?;
            press(cx, w, at(0), 1)?;
            let (from, to) = (at(0), at(2));
            for step in 1..=8 {
                let part = step as f32 / 8.;
                let on = point(
                    from.x + (to.x - from.x) * part,
                    from.y + (to.y - from.y) * part,
                );
                hover(cx, w, on, true)?;
            }
            release(cx, w, to, 1)?;
        }
        ("scroll", 3) => {
            let event = ScrollEvent {
                position: at(0),
                delta: ScrollDelta::Lines(point(0., -n[2])),
                modifiers: Modifiers::default(),
                touch_phase: TouchPhase::Moved,
                source: Default::default(),
            };
            hover(cx, w, at(0), false)?;
            send(cx, w, PlatformInput::Scroll(event))?;
        }
        ("key", _) if !rest.is_empty() => {
            let key: &'static str = rest.to_string().leak();
            let key = Keystroke::parse(key)?;
            cx.update_window(w, |_, window, cx| window.dispatch_keystroke(key, cx))?;
        }
        ("type", _) => {
            for c in rest.chars() {
                let key = Keystroke {
                    key: c.to_lowercase().to_string(),
                    key_char: Some(c.to_string()),
                    modifiers: Modifiers {
                        shift: c.is_uppercase(),
                        ..Modifiers::default()
                    },
                };
                cx.update_window(w, |_, window, cx| window.dispatch_keystroke(key, cx))?;
            }
        }
        ("wait", 1) => pass(cx, w, n[0] as u64)?,
        _ => eprintln!("{HELP}"),
    }
    pass(cx, w, 500)
}

fn main() -> gpui::Result<()> {
    if let Some(code) = launch::with_text_rendering() {
        std::process::exit(code);
    }
    let Some(png) = std::env::args().nth(1) else {
        eprintln!("usage: drive PNG\n{HELP}");
        std::process::exit(2);
    };
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(gpui_wgpu::CosmicTextSystem::new("Archivo")),
        Arc::new(Assets),
        gpui_platform::current_headless_renderer,
    );
    cx.allow_parking();
    cx.update(|cx| -> gpui::Result<()> {
        gpui_component::init(cx);
        cx.text_system().add_fonts(assets::faces())?;
        theme::apply(cx, "dark").map_err(|why| std::io::Error::other(why).into())
    })?;
    let bounds = Bounds {
        origin: point(px(0.), px(0.)),
        size: size(px(1440.), px(900.)),
    };
    let mut ground = Ground::of(|name| std::env::var_os(name));
    if std::env::var_os("XDG_STATE_HOME").is_none() {
        ground.room = windows::KeptRoom::default();
    }
    let window = cx
        .update(|cx| windows::start(ground, Some(WindowBounds::Windowed(bounds)), cx))
        .map_err(std::io::Error::other)?
        .window;
    cx.update_window(window, |_, window, _| window.activate_window())?;
    cx.simulate_window_scale_factor_change(window, 1.);
    pass(&mut cx, window, 3_000)?;
    let mut lines = std::io::stdin().lock().lines();
    loop {
        let image = cx.capture_screenshot(window)?;
        write_png(&png, image.width(), image.height(), image.as_raw())?;
        println!("{png}");
        let Some(line) = lines.next() else {
            return Ok(());
        };
        act(&mut cx, window, line?.trim())?;
    }
}

/// Writes 8-bit RGBA pixels as a PNG, with the image data in stored (uncompressed) deflate
/// blocks, so the tool needs no image library of its own.
fn write_png(path: &str, width: u32, height: u32, rgba: &[u8]) -> std::io::Result<()> {
    let row = width as usize * 4;
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for line in rgba.chunks(row) {
        raw.push(0);
        raw.extend_from_slice(line);
    }
    let mut zlib = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (i, block) in blocks.iter().enumerate() {
        zlib.push(u8::from(i + 1 == blocks.len()));
        let len = block.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut header = Vec::new();
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);

    let mut out = std::fs::File::create(path)?;
    out.write_all(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a])?;
    for (kind, data) in [(b"IHDR", &header), (b"IDAT", &zlib), (b"IEND", &Vec::new())] {
        out.write_all(&(data.len() as u32).to_be_bytes())?;
        let mut chunk = kind.to_vec();
        chunk.extend_from_slice(data);
        out.write_all(&chunk)?;
        out.write_all(&crc32(&chunk).to_be_bytes())?;
    }
    Ok(())
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}
