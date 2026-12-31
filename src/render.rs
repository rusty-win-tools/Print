use crate::{
    document::Reader,
    labels::{self, Fitted, LabelLayout},
    layout::{Area, Content, Plan},
};
use ab_glyph::{Font, ScaleFont, point};
use anyhow::{Result, ensure};
use image::{Rgb, RgbImage, imageops};

pub const PREVIEW_DPI: u32 = 120;
pub const OUTPUT_DPI: u32 = 300;

fn pixels(mm: f32, dpi: u32) -> u32 {
    (mm * dpi as f32 / 25.4).round() as u32
}

pub struct Renderer<'a> {
    plan: &'a Plan,
    reader: Reader,
}

impl<'a> Renderer<'a> {
    pub fn new(plan: &'a Plan) -> Self {
        Self {
            plan,
            reader: Reader::default(),
        }
    }

    pub fn side(&mut self, index: usize, dpi: u32) -> Result<RgbImage> {
        ensure!(index < self.plan.sides(), "Side is outside the layout");
        ensure!(
            (72..=OUTPUT_DPI).contains(&dpi),
            "Use a resolution from 72 to {OUTPUT_DPI} dpi"
        );
        let (mm_w, mm_h) = self.plan.stock.mm();
        let (w, h) = (pixels(mm_w, dpi), pixels(mm_h, dpi));
        let mut canvas = RgbImage::from_pixel(w, h, Rgb([255; 3]));
        match &self.plan.content {
            Content::Documents(doc) => {
                for (p, cell) in doc.order[index].iter().zip(&doc.cells) {
                    let Some(page) = *p else { continue };
                    let x = pixels(cell.x, dpi);
                    let y = pixels(cell.y, dpi);
                    let target = (
                        pixels(cell.x + cell.w, dpi) - x,
                        pixels(cell.y + cell.h, dpi) - y,
                    );
                    let src = self.reader.page(&doc.book, page, target)?;
                    let scale = (target.0 as f32 / src.width() as f32)
                        .min(target.1 as f32 / src.height() as f32);
                    let width = ((src.width() as f32 * scale).round() as u32).clamp(1, target.0);
                    let height = ((src.height() as f32 * scale).round() as u32).clamp(1, target.1);
                    let bitmap = if src.dimensions() == (width, height) {
                        src
                    } else {
                        imageops::resize(&src, width, height, imageops::FilterType::Triangle)
                    };
                    let left = x + (target.0 - width) / 2;
                    let top = y + (target.1 - height) / 2;
                    imageops::replace(&mut canvas, &bitmap, i64::from(left), i64::from(top));
                }
                if doc.fold_mark {
                    let mark = pixels(5., dpi);
                    for y in 0..mark {
                        canvas.put_pixel(w / 2, y, Rgb([85; 3]));
                        canvas.put_pixel(w / 2, h - 1 - y, Rgb([85; 3]));
                    }
                }
            }
            Content::Labels(labels) => {
                for cell in 0..labels.sheet.capacity() {
                    if let Some(record) = labels.at(index, cell) {
                        draw_label(&mut canvas, labels, record, labels.sheet.area(cell), dpi);
                    }
                }
            }
        }
        Ok(canvas)
    }
}

fn draw_label(canvas: &mut RgbImage, labels: &LabelLayout, text: &Fitted, area: Area, dpi: u32) {
    let (x0, y0) = (pixels(area.x, dpi), pixels(area.y, dpi));
    let x1 = pixels(area.x + area.w, dpi).min(canvas.width());
    let y1 = pixels(area.y + area.h, dpi).min(canvas.height());
    if labels.borders {
        let line = Rgb([90; 3]);
        for x in x0..x1 {
            canvas.put_pixel(x, y0, line);
            canvas.put_pixel(x, y1 - 1, line);
        }
        for y in y0..y1 {
            canvas.put_pixel(x0, y, line);
            canvas.put_pixel(x1 - 1, y, line);
        }
    }
    let em = text.size * dpi as f32 / 72.;
    let f = labels::font().as_scaled(labels::scale(em));
    let top = (y0 + y1) as f32 * 0.5 - text.lines.len() as f32 * f.height() * 0.5;
    for (i, line) in text.lines.iter().enumerate() {
        let mut x = if labels.center {
            ((x0 + x1) as f32 - labels::measure(line, em)) * 0.5
        } else {
            (x0 + pixels(labels::PADDING, dpi)) as f32
        };
        let y = top + f.ascent() + i as f32 * f.height();
        let mut previous = None;
        for ch in line.chars() {
            let id = f.glyph_id(ch);
            if let Some(last) = previous {
                x += f.kern(last, id);
            }
            let glyph = id.with_scale_and_position(f.scale(), point(x, y));
            if let Some(outline) = f.outline_glyph(glyph) {
                let origin = outline.px_bounds().min;
                outline.draw(|a, b, alpha| {
                    let px = (origin.x as i32 + a as i32) as u32;
                    let py = (origin.y as i32 + b as i32) as u32;
                    if (x0..x1).contains(&px) && (y0..y1).contains(&py) {
                        let target = canvas.get_pixel_mut(px, py);
                        *target = Rgb([(f32::from(target[0]) * (1. - alpha)) as u8; 3]);
                    }
                });
            }
            x += f.h_advance(id);
            previous = Some(id);
        }
    }
}
