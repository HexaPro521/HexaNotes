//! Drawing with a pen, a finger or the mouse. A drawing is a picture among the note's images
//! that also carries its lines, so it can be changed later.

use crate::anim;
use crate::app::{App, Mode};
use crate::dialogs::Dialog;
use crate::edit;
use crate::files;
use crate::platform::{self, is_touch};
use eframe::egui::{
    self, Align2, Button, Color32, CornerRadius, Event, Frame, Key, Margin, Modifiers, Panel, Pos2, Rect,
    Response, Role, Sense, Shape, Stroke as Line, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use std::io::Cursor;
use std::ops::Range;
use std::sync::Arc;

/// The size of the paper. The picture ends below the last line.
const PAGE: Vec2 = vec2(800.0, 1600.0);
const LEAST: f32 = 120.0;
/// Distance between the printed lines.
const RULE: f32 = 32.0;
const MOST_ZOOM: f32 = 8.0;
/// The part of the PNG file with the lines: optional, private, and safe to copy.
const CHUNK: &[u8; 4] = b"hxDr";
const VERSION: u8 = 1;
const MARKER_ALPHA: f32 = 0.4;

const COLORS: [(&str, Color32); 6] = [
    ("Black", Color32::from_rgb(0x20, 0x20, 0x24)),
    ("Blue", Color32::from_rgb(0x1d, 0x5f, 0xd6)),
    ("Red", Color32::from_rgb(0xd9, 0x2d, 0x3a)),
    ("Green", Color32::from_rgb(0x1a, 0x8f, 0x4b)),
    ("Orange", Color32::from_rgb(0xf0, 0x8a, 0x12)),
    ("Purple", Color32::from_rgb(0x8b, 0x3f, 0xd1)),
];
const SIZES: [(&str, f32); 3] = [("Thin", 2.0), ("Medium", 4.0), ("Thick", 8.0)];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Pen,
    Marker,
    Eraser,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Paper {
    #[default]
    Plain,
    Lines,
    Squares,
}

/// One line. Every point has its own width, for pens that feel pressure.
#[derive(Clone, PartialEq, Debug)]
pub struct Stroke {
    marker: bool,
    color: [u8; 3],
    points: Vec<(Pos2, f32)>,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Page {
    pub paper: Paper,
    pub strokes: Vec<Arc<Stroke>>,
}

/// The drawing that is open.
pub struct Drawing {
    pub page: Page,
    undo: Vec<Page>,
    redo: Vec<Page>,
    /// The line being drawn.
    current: Option<Stroke>,
    /// Whether the eraser has already taken something since it went down.
    erasing: bool,
    pub tool: Tool,
    color: usize,
    size: usize,
    force: Option<f32>,
    last: Option<Pos2>,
    zoom: f32,
    /// Pixels per unit of the paper.
    scale: f32,
    /// The place on the paper at the top left of the window.
    corner: Vec2,
    /// Two fingers move the paper, and draw again only after both were lifted.
    pinched: bool,
    /// The picture in the note, and where a new one goes.
    link: Option<String>,
    at: Range<usize>,
    /// The note as it was, for cancelling.
    before: String,
    /// What the note already has.
    kept: Page,
}

impl Page {
    /// The height of the picture.
    fn height(&self) -> f32 {
        let low = self.strokes.iter().flat_map(|s| &s.points).map(|(p, w)| p.y + w / 2.0).fold(0.0, f32::max);
        (low + 24.0).clamp(LEAST, PAGE.y)
    }

    /// The paper's own lines, as start and end.
    fn rules(&self, height: f32) -> Vec<(Pos2, Pos2)> {
        let steps = |to: f32| (1..).map(|i| i as f32 * RULE).take_while(move |v| *v < to);
        let mut lines = vec![];
        if self.paper != Paper::Plain {
            lines.extend(steps(height).map(|y| (pos2(0.0, y), pos2(PAGE.x, y))));
        }
        if self.paper == Paper::Squares {
            lines.extend(steps(PAGE.x).map(|x| (pos2(x, 0.0), pos2(x, height))));
        }
        lines
    }

    fn pack(&self) -> Vec<u8> {
        let mut out = vec![VERSION, self.paper as u8];
        for s in &self.strokes {
            out.push(s.marker as u8);
            out.extend(s.color);
            out.extend((s.points.len() as u32).to_be_bytes());
            for (p, w) in &s.points {
                out.extend(((p.x * 20.0).round() as u16).to_be_bytes());
                out.extend(((p.y * 20.0).round() as u16).to_be_bytes());
                out.push((w * 5.0).round().clamp(1.0, 255.0) as u8);
            }
        }
        out
    }

    fn unpack(mut b: &[u8]) -> Option<Self> {
        fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
            let (a, rest) = b.split_at_checked(n)?;
            *b = rest;
            Some(a)
        }
        let head = take(&mut b, 2)?;
        if head[0] != VERSION {
            return None;
        }
        let paper = [Paper::Plain, Paper::Lines, Paper::Squares].into_iter().find(|p| *p as u8 == head[1])?;
        let mut strokes = vec![];
        while !b.is_empty() {
            let h = take(&mut b, 8)?;
            let count = u32::from_be_bytes(h[4..8].try_into().ok()?) as usize;
            let points = take(&mut b, count.checked_mul(5)?)?
                .chunks_exact(5)
                .map(|c| {
                    let n = |i: usize| u16::from_be_bytes([c[i], c[i + 1]]) as f32 / 20.0;
                    (pos2(n(0).min(PAGE.x), n(2).min(PAGE.y)), c[4].max(1) as f32 / 5.0)
                })
                .collect::<Vec<_>>();
            if !points.is_empty() {
                strokes.push(Arc::new(Stroke { marker: h[0] == 1, color: [h[1], h[2], h[3]], points }));
            }
        }
        Some(Self { paper, strokes })
    }

    /// The picture, with the lines in it.
    pub fn to_png(&self) -> files::Result<Vec<u8>> {
        let height = self.height();
        // Sharp, but not larger than a graphics card takes.
        let scale = (platform::MAX_IMAGE.min(2048) as f32 / height).min(2.0);
        let (w, h) = ((PAGE.x * scale) as u32, (height * scale) as u32);
        let mut image = image::RgbImage::from_pixel(w, h, image::Rgb([255; 3]));
        let rule = rule_color();
        for (a, b) in self.rules(height) {
            let ends = [(a, 1.0), (b, 1.0)];
            ink(&mut image, &ends, scale, [rule.r(), rule.g(), rule.b()], 1.0);
        }
        for s in &self.strokes {
            ink(&mut image, &s.points, scale, s.color, if s.marker { MARKER_ALPHA } else { 1.0 });
        }
        let mut png = Vec::new();
        image.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)?;
        // The lines go before the end mark, which is always 12 bytes.
        let end = png.split_off(png.len() - 12);
        let data = self.pack();
        png.extend((data.len() as u32).to_be_bytes());
        png.extend(CHUNK);
        png.extend(&data);
        png.extend(crc([CHUNK, &data[..]]).to_be_bytes());
        png.extend(end);
        Ok(png)
    }

    pub fn from_png(png: &[u8]) -> Option<Self> {
        let mut rest = png.strip_prefix(b"\x89PNG\r\n\x1a\n")?;
        while let Some((head, more)) = rest.split_at_checked(8) {
            let len = u32::from_be_bytes(head[..4].try_into().ok()?) as usize;
            let data = more.get(..len)?;
            if &head[4..] == CHUNK {
                return Self::unpack(data);
            }
            rest = more.get(len + 4..)?;
        }
        None
    }
}

/// The checksum of a PNG chunk.
fn crc(parts: [&[u8]; 2]) -> u32 {
    let mut c = !0u32;
    for byte in parts.into_iter().flatten() {
        c ^= *byte as u32;
        for _ in 0..8 {
            c = if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

fn rule_color() -> Color32 {
    Color32::from_gray(214)
}

/// The distance to a line whose width changes, less than zero on the ink.
fn distance(p: Pos2, (a, wa): (Pos2, f32), (b, wb): (Pos2, f32)) -> f32 {
    let d = b - a;
    let t = if d == Vec2::ZERO { 0.0 } else { ((p - a).dot(d) / d.length_sq()).clamp(0.0, 1.0) };
    p.distance(a + d * t) - (wa + (wb - wa) * t) / 2.0
}

/// Puts one line into the picture. It covers itself only once, which matters for the marker.
fn ink(image: &mut image::RgbImage, points: &[(Pos2, f32)], scale: f32, color: [u8; 3], alpha: f32) {
    let points: Vec<(Pos2, f32)> = points.iter().map(|(p, w)| (*p * scale, (w * scale).max(1.0))).collect();
    let size = vec2(image.width() as f32, image.height() as f32);
    let clip = |r: Rect| r.expand(1.5).intersect(Rect::from_min_size(Pos2::ZERO, size - Vec2::splat(1.0)));
    let around = |(p, w): &(Pos2, f32)| Rect::from_center_size(*p, Vec2::splat(*w));
    let all = clip(points.iter().map(around).fold(Rect::NOTHING, Rect::union));
    if !all.is_positive() {
        return;
    }
    let (x0, y0) = (all.left() as usize, all.top() as usize);
    let (w, h) = (all.right() as usize - x0 + 1, all.bottom() as usize - y0 + 1);
    let mut cover = vec![0u8; w * h];
    for i in 0..points.len() {
        let (a, b) = (points[i], points[(i + 1).min(points.len() - 1)]);
        let r = clip(around(&a).union(around(&b)));
        if !r.is_positive() {
            continue;
        }
        for y in r.top() as usize..=r.bottom() as usize {
            for x in r.left() as usize..=r.right() as usize {
                let d = distance(pos2(x as f32 + 0.5, y as f32 + 0.5), a, b);
                let c = &mut cover[(y - y0) * w + x - x0];
                *c = (*c).max(((0.5 - d).clamp(0.0, 1.0) * 255.0) as u8);
            }
        }
    }
    for (i, c) in cover.iter().enumerate().filter(|(_, c)| **c > 0) {
        let a = *c as f32 / 255.0 * alpha;
        let pixel = image.get_pixel_mut((i % w + x0) as u32, (i / w + y0) as u32);
        for (to, from) in pixel.0.iter_mut().zip(color) {
            *to = (*to as f32 + (from as f32 - *to as f32) * a).round() as u8;
        }
    }
}

/// Links to the drawings of a note, in order.
pub fn links(body: &str) -> Vec<String> {
    let mut found: Vec<String> = vec![];
    for name in files::attachment_names(body) {
        if name.starts_with("drawing") && name.ends_with(".png") && !found.contains(&name) {
            found.push(name);
        }
    }
    found
}

impl Drawing {
    fn new(page: Page, link: Option<String>, at: Range<usize>, before: String) -> Self {
        Self {
            kept: page.clone(),
            page,
            undo: vec![],
            redo: vec![],
            current: None,
            erasing: false,
            tool: Tool::Pen,
            color: 0,
            size: 0,
            force: None,
            last: None,
            zoom: 1.0,
            scale: 1.0,
            corner: Vec2::ZERO,
            pinched: false,
            link,
            at,
            before,
        }
    }

    pub fn changed(&self) -> bool {
        !self.undo.is_empty()
    }

    fn remember(&mut self) {
        self.undo.push(self.page.clone());
        self.redo.clear();
    }

    fn step(&mut self, back: bool) {
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        if let Some(page) = from.pop() {
            to.push(std::mem::replace(&mut self.page, page));
        }
    }

    fn width(&self) -> f32 {
        // On a small screen, lines are as thick as on a large one, and finer after zooming in.
        let w = SIZES[self.size].1 * (1.0 / self.scale).max(1.0 / self.zoom).min(2.0);
        match self.tool {
            Tool::Marker => w * 4.0,
            // Without pressure the line has the chosen width.
            Tool::Pen => w * self.force.map_or(1.0, |f| 0.45 + 1.1 * f.clamp(0.0, 1.0)),
            Tool::Eraser => w * 4.0,
        }
    }

    fn point(&mut self, p: Pos2) {
        let p = p.clamp(Pos2::ZERO, PAGE.to_pos2());
        let last = self.last.replace(p).unwrap_or(p);
        if self.tool == Tool::Eraser {
            let reach = self.width();
            let hit = |s: &Stroke| {
                // Close enough together to miss nothing.
                let steps = (last.distance(p) / (reach / 2.0)).ceil().max(1.0) as usize;
                (0..=steps).any(|i| {
                    let at = last.lerp(p, i as f32 / steps as f32);
                    let n = s.points.len();
                    (0..n).any(|i| distance(at, s.points[i], s.points[(i + 1).min(n - 1)]) < reach / 2.0)
                })
            };
            if self.page.strokes.iter().any(|s| hit(s)) {
                if !self.erasing {
                    self.remember();
                    self.erasing = true;
                }
                self.page.strokes.retain(|s| !hit(s));
            }
            return;
        }
        let (marker, width) = (self.tool == Tool::Marker, self.width());
        let c = COLORS[self.color].1;
        let line = self.current.get_or_insert_with(|| Stroke { marker, color: [c.r(), c.g(), c.b()], points: vec![] });
        match line.points.last() {
            None => line.points.push((p, width)),
            // Follows a little behind, which takes the shaking out.
            Some(&(q, w)) if q.distance(p) > 0.8 => line.points.push((q.lerp(p, 0.65), w + (width - w) * 0.3)),
            _ => {}
        }
    }

    fn lift(&mut self) {
        let end = self.last.take();
        self.erasing = false;
        self.force = None;
        if let Some(mut line) = self.current.take() {
            if let (Some(p), Some(&(q, w))) = (end, line.points.last())
                && p != q
            {
                line.points.push((p, w));
            }
            self.remember();
            self.page.strokes.push(Arc::new(line));
        }
    }

    fn canvas(&mut self, ui: &mut Ui) {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, "Drawing paper"));
        let fit = (rect.width() / PAGE.x).min(1.5);
        let old = fit * self.zoom;
        if response.contains_pointer() || self.pinched {
            let (zoom, scroll, middle) = ui.input(|i| match i.multi_touch() {
                Some(t) => (t.zoom_delta, t.translation_delta, Some(t.center_pos)),
                None => (i.zoom_delta(), i.smooth_scroll_delta(), i.pointer.hover_pos()),
            });
            self.corner -= scroll / old;
            if zoom != 1.0 && let Some(m) = middle {
                self.zoom = (self.zoom * zoom).clamp(1.0, MOST_ZOOM);
                // What is under the fingers stays there.
                self.corner += (m - rect.min) * (1.0 / old - 1.0 / (fit * self.zoom));
            }
        }
        let scale = fit * self.zoom;
        self.scale = scale;
        let view = rect.size() / scale;
        for i in 0..2 {
            let spare = PAGE[i] - view[i];
            // Paper that is narrower than the window lies in its middle.
            self.corner[i] = if spare < 0.0 { if i == 0 { spare / 2.0 } else { 0.0 } } else { self.corner[i].clamp(0.0, spare) };
        }
        let corner = self.corner;
        let to_page = |p: Pos2| ((p - rect.min) / scale + corner).to_pos2();
        let to_screen = |p: Pos2| rect.min + (p.to_vec2() - corner) * scale;

        if ui.input(|i| i.multi_touch().is_some()) {
            // The first finger didn't mean to draw.
            self.pinched = true;
            self.current = None;
            self.last = None;
        } else if !ui.input(|i| i.any_touches()) {
            self.pinched = false;
        }
        let down = response.is_pointer_button_down_on() && !self.pinched;
        if down {
            let first = self.last.is_none();
            let (events, at) = ui.input(|i| (i.raw.events.clone(), i.pointer.interact_pos()));
            for e in events {
                match e {
                    Event::Touch { force, .. } => self.force = force.filter(|f| *f > 0.0),
                    Event::PointerButton { pos, pressed: true, .. } if first => self.point(to_page(pos)),
                    Event::PointerMoved(pos) if self.last.is_some() => self.point(to_page(pos)),
                    _ => {}
                }
            }
            if self.last.is_none() && let Some(at) = at {
                self.point(to_page(at));
            }
        } else if self.last.is_some() {
            if let Some(at) = ui.input(|i| i.pointer.interact_pos()) {
                self.point(to_page(at));
            }
            self.lift();
        }

        let painter = ui.painter_at(rect);
        let sheet = Rect::from_min_max(to_screen(Pos2::ZERO), to_screen(PAGE.to_pos2()));
        painter.rect_filled(sheet, CornerRadius::ZERO, Color32::WHITE);
        for (a, b) in self.page.rules(PAGE.y) {
            painter.line_segment([to_screen(a), to_screen(b)], Line::new(scale.clamp(1.0, 2.0), rule_color()));
        }
        let shown = rect.expand(4.0);
        for s in self.page.strokes.iter().map(|s| &**s).chain(&self.current) {
            paint(&painter, s, scale, &to_screen, shown);
        }
        if self.page.strokes.is_empty() && self.current.is_none() {
            let text = if is_touch() { "Draw here. Two fingers move and enlarge the paper." } else { "Draw here" };
            let font = egui::FontId::proportional(15.0);
            painter.text(rect.center(), Align2::CENTER_CENTER, text, font, Color32::from_gray(130));
        }
        if self.tool == Tool::Eraser && let Some(p) = response.hover_pos().filter(|_| !is_touch() || down) {
            painter.circle_stroke(p, self.width() / 2.0 * scale, Line::new(1.5, Color32::from_gray(110)));
        }
    }

    /// The tools. Returns whether to keep the drawing or to drop it.
    fn bar(&mut self, ui: &mut Ui) -> Option<bool> {
        let mut end = None;
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        ui.horizontal_wrapped(|ui| {
            for (tool, name) in [(Tool::Pen, "Pen"), (Tool::Marker, "Marker"), (Tool::Eraser, "Eraser")] {
                if ui.add(Button::selectable(self.tool == tool, name)).clicked() {
                    self.tool = tool;
                }
            }
            ui.add_space(4.0);
            for (i, (name, w)) in SIZES.into_iter().enumerate() {
                let on = self.size == i;
                if dot(ui, name, w + 2.0, ui.visuals().strong_text_color(), on).clicked() {
                    self.size = i;
                }
            }
            ui.add_space(4.0);
            for (i, (name, color)) in COLORS.into_iter().enumerate() {
                if dot(ui, name, 18.0, color, self.color == i && self.tool != Tool::Eraser).clicked() {
                    self.color = i;
                    if self.tool == Tool::Eraser {
                        self.tool = Tool::Pen;
                    }
                }
            }
            ui.add_space(4.0);
            if ui.add_enabled(!self.undo.is_empty(), Button::new("Undo")).clicked() {
                self.step(true);
            }
            if ui.add_enabled(!self.redo.is_empty(), Button::new("Redo")).clicked() {
                self.step(false);
            }
            ui.menu_button("Paper", |ui| {
                for (paper, name) in [(Paper::Plain, "Plain"), (Paper::Lines, "Lines"), (Paper::Squares, "Squares")] {
                    if ui.radio(self.page.paper == paper, name).clicked() && self.page.paper != paper {
                        self.remember();
                        self.page.paper = paper;
                    }
                }
                ui.separator();
                if ui.add_enabled(!self.page.strokes.is_empty(), Button::new("Erase everything")).clicked() {
                    self.remember();
                    self.page.strokes.clear();
                }
                if ui.button("Whole width").clicked() {
                    self.zoom = 1.0;
                }
            });
            ui.add_space(4.0);
            if ui.button("Cancel").clicked() {
                end = Some(false);
            }
            if hexa_ui::primary(ui, &hexa_ui::NOTES, "Done").clicked() {
                end = Some(true);
            }
        });
        end
    }

    fn keys(&mut self, ctx: &egui::Context) -> bool {
        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || i.consume_key(Modifiers::COMMAND, Key::Y) {
                self.step(false);
            }
            if i.consume_key(Modifiers::COMMAND, Key::Z) {
                self.step(true);
            }
            i.consume_key(Modifiers::NONE, Key::Escape)
        })
    }
}

fn paint(painter: &egui::Painter, s: &Stroke, scale: f32, to_screen: &impl Fn(Pos2) -> Pos2, shown: Rect) {
    let points: Vec<(Pos2, f32)> = s.points.iter().map(|(p, w)| (to_screen(*p), (w * scale).max(0.8))).collect();
    let around = points.iter().map(|(p, w)| Rect::from_center_size(*p, Vec2::splat(*w))).fold(Rect::NOTHING, Rect::union);
    if !around.intersects(shown) {
        return;
    }
    let [r, g, b] = s.color;
    let color = Color32::from_rgb(r, g, b);
    let (first, width) = points[0];
    if s.marker {
        let color = color.gamma_multiply(MARKER_ALPHA);
        if points.len() == 1 {
            painter.circle_filled(first, width / 2.0, color);
        } else {
            painter.add(Shape::line(points.iter().map(|p| p.0).collect(), Line::new(width, color)));
        }
        return;
    }
    if points.iter().all(|p| p.1 == width) {
        painter.add(Shape::line(points.iter().map(|p| p.0).collect(), Line::new(width, color)));
        for p in [first, points[points.len() - 1].0] {
            painter.circle_filled(p, width / 2.0, color);
        }
        return;
    }
    for pair in points.windows(2) {
        painter.line_segment([pair[0].0, pair[1].0], Line::new((pair[0].1 + pair[1].1) / 2.0, color));
    }
    for (p, w) in points {
        painter.circle_filled(p, w / 2.0, color);
    }
}

/// A round button.
fn dot(ui: &mut Ui, name: &str, size: f32, color: Color32, on: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(if is_touch() { 36.0 } else { 28.0 }), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, on, name));
    let v = ui.visuals();
    if on || response.hovered() || response.has_focus() {
        let fill = if on { v.selection.bg_fill } else { v.widgets.hovered.weak_bg_fill };
        ui.painter().rect_filled(rect, 6, fill);
    }
    // The outline keeps black visible on a dark window.
    ui.painter().circle(rect.center(), size / 2.0, color, Line::new(1.0, v.weak_text_color()));
    response.on_hover_text(name)
}

impl App {
    /// Opens the drawing with this file name, or empty paper.
    pub fn open_drawing(&mut self, ctx: &egui::Context, name: Option<String>) {
        let at = self.selection(ctx);
        let Some(note) = self.note.as_ref().filter(|n| !n.trashed) else { return };
        let page = match &name {
            None => Some(Page::default()),
            Some(name) => self.platform.attachment(name).and_then(|b| Page::from_png(&b)),
        };
        let Some(page) = page else {
            return self.error("This picture can’t be changed: it doesn’t have the lines of a drawing in it");
        };
        let link = name.map(|n| format!("{}/{n}", files::ATTACHMENTS));
        self.drawing = Some(Drawing::new(page, link, at, note.body.clone()));
        self.find.open = false;
        ctx.memory_mut(|m| m.stop_text_input());
    }

    /// Puts what is drawn so far into the note, so that nothing is lost.
    pub fn keep_drawing(&mut self) -> bool {
        let (Some(d), Some(note)) = (&mut self.drawing, &mut self.note) else { return true };
        d.lift();
        if d.page == d.kept || (d.link.is_none() && d.page.strokes.is_empty()) {
            return true;
        }
        let saved = d.page.to_png().and_then(|png| files::store_attachment(&mut self.platform, "drawing.png", &png));
        match saved {
            Ok(link) => {
                match &d.link {
                    Some(old) => note.body = note.body.replace(&format!("]({old})"), &format!("]({link})")),
                    None => {
                        edit::insert_block(&mut note.body, d.at.clone(), &format!("![drawing]({link})"));
                    }
                }
                d.link = Some(link);
                d.kept = d.page.clone();
                self.touched();
                true
            }
            Err(e) => {
                self.error(format!("The drawing could not be saved: {e}"));
                false
            }
        }
    }

    pub fn close_drawing(&mut self, ctx: &egui::Context, keep: bool) {
        if keep {
            if !self.keep_drawing() {
                return;
            }
            // Shows the picture, not only its name.
            if self.mode == Mode::Edit && self.drawing.as_ref().is_some_and(|d| d.link.is_some()) {
                self.mode = if self.compact { Mode::Read } else { Mode::Split };
            }
        }
        let Some(d) = self.drawing.take() else { return };
        if let Some(note) = &mut self.note {
            if !keep && note.body != d.before {
                note.body = d.before;
                self.touched();
            }
            let end = self.note.as_ref().map_or(0, |n| d.at.end.min(n.body.len()));
            self.select(ctx, end..end);
        }
        ctx.request_repaint();
    }

    /// Closes the drawing, and asks first if something would be lost.
    pub fn cancel_drawing(&mut self, ctx: &egui::Context) {
        if self.drawing.as_ref().is_some_and(Drawing::changed) {
            self.dialog = Some(Dialog::DropDrawing);
            self.dialog_opened = true;
        } else {
            self.close_drawing(ctx, false);
        }
    }

    pub fn drawing_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let busy = self.dialog.is_some();
        let fill = ui.visuals().panel_fill;
        let mut end = None;
        let Some(d) = &mut self.drawing else { return };
        if !busy && d.keys(&ctx) {
            end = Some(false);
        }
        let margin = Margin::symmetric(12, 8);
        // Below the paper on a phone, where the thumbs are.
        let bar = if self.compact { Panel::bottom("drawing-tools") } else { Panel::top("drawing-tools") };
        bar.frame(Frame::NONE.fill(fill).inner_margin(margin)).show(ui, |ui| end = d.bar(ui).or(end));
        let desk = ui.visuals().extreme_bg_color;
        egui::CentralPanel::no_frame().frame(Frame::NONE.fill(desk)).show(ui, |ui| {
            let t = anim::since_change(&ctx, "drawing", true);
            anim::enter(ui, t, vec2(0.0, 10.0), |ui| d.canvas(ui));
        });
        match end {
            Some(true) => self.close_drawing(&ctx, true),
            Some(false) => self.cancel_drawing(&ctx),
            None => {}
        }
    }

    /// The buttons that open drawings.
    pub fn drawing_menu(&mut self, ui: &mut Ui, new: bool) {
        use crate::app::Action;
        let Some(note) = &self.note else { return };
        let names = links(&note.body);
        let mut chosen = None;
        if names.is_empty() {
            let tip = "Draw with a pen, a finger or the mouse";
            if new && ui.add(Button::new("Draw").frame_when_inactive(false)).on_hover_text(tip).clicked() {
                chosen = Some(None);
            }
        } else {
            let body = note.body.clone();
            let base = self.platform.image_base(ui.ctx(), &body);
            ui.menu_button(if new { "Draw" } else { "Change a drawing" }, |ui| {
                if new && ui.button("New drawing").clicked() {
                    chosen = Some(None);
                }
                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    for (i, name) in names.iter().enumerate() {
                        let picture = egui::Image::new(format!("{base}{}/{name}", files::ATTACHMENTS)).fit_to_exact_size(vec2(96.0, 60.0));
                        if ui.add(Button::image_and_text(picture, format!("Change drawing {}", i + 1))).clicked() {
                            chosen = Some(Some(name.clone()));
                        }
                    }
                });
            });
        }
        self.actions.extend(chosen.map(Action::Draw));
    }
}

/// Where the paper is, for tests.
#[cfg(test)]
pub const PAPER: &str = "Drawing paper";

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Page {
        let line = |marker, points: &[(f32, f32, f32)]| {
            let points = points.iter().map(|(x, y, w)| (pos2(*x, *y), *w)).collect();
            Arc::new(Stroke { marker, color: [200, 0, 0], points })
        };
        let strokes = vec![
            line(false, &[(100.0, 50.0, 8.0), (300.0, 50.0, 8.0)]),
            line(true, &[(200.0, 20.0, 20.0), (200.0, 90.0, 20.0), (200.0, 20.0, 20.0)]),
            line(false, &[(500.0, 400.0, 4.0)]),
        ];
        Page { paper: Paper::Squares, strokes }
    }

    #[test]
    fn a_drawing_survives_in_its_picture() {
        let png = page().to_png().unwrap();
        assert_eq!(Page::from_png(&png).unwrap(), page());
        let image = image::load_from_memory(&png).unwrap().to_rgb8();
        assert_eq!(image.dimensions(), (1600, 852));
        assert_eq!(image.get_pixel(250, 100).0, [200, 0, 0]);
        // The marker lets the paper through, and going back over it changes nothing.
        assert_eq!(image.get_pixel(400, 150).0, [233, 153, 153]);
        assert_eq!(image.get_pixel(1000, 800).0, [200, 0, 0]);
        assert_eq!(image.get_pixel(1100, 30).0, [255, 255, 255]);
        assert_eq!(image.get_pixel(1100, 64).0, [214, 214, 214]);
        // Damaged files are refused, never a crash.
        let at = png.windows(4).position(|w| w == CHUNK).unwrap();
        for cut in [0, 5, 20, at + 6, at + 30, png.len() - 14] {
            let _ = Page::from_png(&png[..cut]);
        }
        assert!(Page::unpack(&[VERSION, 0, 1, 0, 0, 0, 255, 255, 255, 255, 1]).is_none());
        assert_eq!(crc([b"IEND", b""]), 0xAE42_6082);
    }

    #[test]
    fn long_drawings_stay_small_enough() {
        let mut page = page();
        page.strokes.push(Arc::new(Stroke { marker: false, color: [0; 3], points: vec![(PAGE.to_pos2(), 8.0)] }));
        let image = image::load_from_memory(&page.to_png().unwrap()).unwrap();
        assert!(image.width().max(image.height()) <= 2048);
    }

    #[test]
    fn the_eraser_takes_whole_lines() {
        let mut d = Drawing::new(page(), None, 0..0, String::new());
        d.tool = Tool::Eraser;
        d.point(pos2(150.0, 200.0));
        assert!(!d.changed());
        d.point(pos2(150.0, 10.0));
        d.lift();
        assert_eq!(d.page.strokes.len(), 2);
        d.step(true);
        assert_eq!(d.page, page());
        d.step(false);
        assert_eq!(d.page.strokes.len(), 2);
    }
}
