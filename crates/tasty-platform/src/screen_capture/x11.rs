//! One root-sized override-redirect window covers all XRandR outputs at native resolution.
//! The private connection owns the grabs, pixmaps and window. Drop it before encoding.
use anyhow::{Context as _, ensure};
use std::path::Path;
use x11rb::connection::Connection;
use x11rb::image::{Image, PixelLayout};
use x11rb::protocol::Event;
use x11rb::protocol::render::{Color, ConnectionExt as _, PictOp};
use x11rb::protocol::xproto::*;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{CURRENT_TIME, NONE};

pub(super) struct Region {
    pixels: Image<'static>,
    layout: PixelLayout,
}

impl Region {
    pub(super) fn write_png(self, path: &Path) -> anyhow::Result<()> {
        let (w, h) = (self.pixels.width(), self.pixels.height());
        let mut bytes = Vec::with_capacity(usize::from(w) * usize::from(h) * 3);
        for y in 0..h {
            for x in 0..w {
                let (r, g, b) = self.layout.decode(self.pixels.get_pixel(x, y));
                bytes.extend([(r >> 8) as u8, (g >> 8) as u8, (b >> 8) as u8]);
            }
        }
        let mut encoder = png::Encoder::new(std::fs::File::create(path)?, w.into(), h.into());
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&bytes)?;
        writer.finish()?;
        Ok(())
    }
}

fn rectangle((ax, ay): (i16, i16), x: i16, y: i16) -> Rectangle {
    Rectangle {
        x: ax.min(x),
        y: ay.min(y),
        width: ax.abs_diff(x),
        height: ay.abs_diff(y),
    }
}

pub(super) fn select() -> anyhow::Result<Option<Region>> {
    let (conn, index) = x11rb::connect(None)?;
    let screen = &conn.setup().roots[index];
    let (root, depth) = (screen.root, screen.root_depth);
    let (width, height) = (screen.width_in_pixels, screen.height_in_pixels);
    let visual = screen
        .allowed_depths
        .iter()
        .flat_map(|d| &d.visuals)
        .find(|v| v.visual_id == screen.root_visual)
        .context("X11 root visual")?;
    let layout = PixelLayout::from_visual_type(*visual)?;
    let formats = conn.render_query_pict_formats()?.reply()?;
    let format = formats
        .screens
        .get(index)
        .context("XRender screen")?
        .depths
        .iter()
        .flat_map(|d| &d.visuals)
        .find(|v| v.visual == screen.root_visual)
        .context("XRender root visual")?
        .format;
    let original = conn.generate_id()?;
    let dim = conn.generate_id()?;
    let gc = conn.generate_id()?;
    let picture = conn.generate_id()?;
    conn.create_pixmap(depth, original, root, width, height)?
        .check()?;
    conn.create_pixmap(depth, dim, root, width, height)?
        .check()?;
    conn.create_gc(
        gc,
        root,
        &CreateGCAux::new()
            .graphics_exposures(0)
            .subwindow_mode(SubwindowMode::INCLUDE_INFERIORS)
            .foreground(screen.white_pixel),
    )?
    .check()?;
    conn.copy_area(root, original, gc, 0, 0, 0, 0, width, height)?
        .check()?;
    conn.copy_area(original, dim, gc, 0, 0, 0, 0, width, height)?
        .check()?;
    conn.render_create_picture(picture, dim, format, &Default::default())?
        .check()?;
    conn.render_fill_rectangles(
        PictOp::OVER,
        picture,
        Color {
            alpha: u16::MAX / 2,
            ..Default::default()
        },
        &[Rectangle {
            x: 0,
            y: 0,
            width,
            height,
        }],
    )?
    .check()?;
    let font = conn.generate_id()?;
    let cross = conn.generate_id()?;
    conn.open_font(font, b"cursor")?.check()?;
    // XC_crosshair and its mask in the standard X cursor font.
    conn.create_glyph_cursor(
        cross,
        font,
        font,
        34,
        35,
        0,
        0,
        0,
        u16::MAX,
        u16::MAX,
        u16::MAX,
    )?
    .check()?;
    let window = conn.generate_id()?;
    let buttons = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::BUTTON1_MOTION;
    conn.create_window(
        depth,
        window,
        root,
        0,
        0,
        width,
        height,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .override_redirect(1)
            .background_pixmap(dim)
            .cursor(cross)
            .event_mask(buttons | EventMask::KEY_PRESS | EventMask::STRUCTURE_NOTIFY),
    )?
    .check()?;
    conn.change_property8(
        PropMode::REPLACE,
        window,
        AtomEnum::WM_NAME,
        AtomEnum::STRING,
        b"Tasty Capture",
    )?;
    conn.map_window(window)?.check()?;
    let mode = GrabMode::ASYNC;
    ensure!(
        conn.grab_keyboard(false, window, CURRENT_TIME, mode, mode)?
            .reply()?
            .status
            == GrabStatus::SUCCESS,
        "keyboard busy"
    );
    ensure!(
        conn.grab_pointer(
            false,
            window,
            buttons,
            mode,
            mode,
            NONE,
            cross,
            CURRENT_TIME
        )?
        .reply()?
        .status
            == GrabStatus::SUCCESS,
        "pointer busy"
    );
    let mut anchor = None;
    let mut previous: Option<Rectangle> = None;
    loop {
        match conn.wait_for_event()? {
            Event::UnmapNotify(_) | Event::DestroyNotify(_) => return Ok(None),
            Event::KeyPress(e) => {
                if conn
                    .get_keyboard_mapping(e.detail, 1)?
                    .reply()?
                    .keysyms
                    .contains(&0xff1b)
                {
                    return Ok(None);
                }
            }
            Event::ButtonPress(e) if e.detail == 1 => anchor = Some((e.root_x, e.root_y)),
            Event::MotionNotify(e) if let Some(a) = anchor => {
                if let Some(r) = previous.take() {
                    conn.clear_area(false, window, r.x, r.y, r.width + 1, r.height + 1)?;
                }
                let r = rectangle(a, e.root_x, e.root_y);
                if r.width != 0 && r.height != 0 {
                    conn.copy_area(original, window, gc, r.x, r.y, r.x, r.y, r.width, r.height)?;
                    conn.poly_rectangle(window, gc, &[r])?;
                    previous = Some(r);
                }
                conn.flush()?;
            }
            Event::ButtonRelease(e)
                if e.detail == 1
                    && let Some(a) = anchor =>
            {
                let r = rectangle(a, e.root_x, e.root_y);
                if r.width == 0 || r.height == 0 {
                    return Ok(None);
                }
                let (pixels, _) = Image::get(&conn, original, r.x, r.y, r.width, r.height)?;
                return Ok(Some(Region { pixels, layout }));
            }
            _ => {}
        }
    }
}
