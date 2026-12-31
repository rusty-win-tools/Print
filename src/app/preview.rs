use crate::{
    document::Book,
    labels::LabelSpec,
    layout::{Content, PageSpec, Plan},
    render::{PREVIEW_DPI, Renderer},
    worker::Task,
};
use anyhow::Result;
use pulse_ui::{self as p, Palette, egui::*};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

struct Rendered {
    plan: Arc<Plan>,
    side: usize,
    image: ColorImage,
}

enum Input {
    Pages(Book, PageSpec, bool),
    Labels(LabelSpec),
    Existing(Arc<Plan>),
}

impl Input {
    fn render(self, index: usize) -> Result<Rendered> {
        let plan = match self {
            Self::Pages(book, options, impose) => {
                Arc::new(Plan::documents(book, &options, impose)?)
            }
            Self::Labels(options) => Arc::new(Plan::labels(&options)?),
            Self::Existing(plan) => plan,
        };
        let side = index.min(plan.sides().saturating_sub(1));
        let image = Renderer::new(&plan).side(side, PREVIEW_DPI)?;
        let image = ColorImage::from_rgb(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        );
        Ok(Rendered { plan, side, image })
    }
}

pub struct Preview {
    due: Option<Instant>,
    worker: Option<Task<Rendered>>,
    error: Option<String>,
    plan: Option<Arc<Plan>>,
    texture: Option<TextureHandle>,
    side: usize,
    zoom: f32,
    guides: bool,
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            due: Some(Instant::now()),
            worker: None,
            error: None,
            plan: None,
            texture: None,
            side: 0,
            zoom: 1.,
            guides: true,
        }
    }
}

impl Preview {
    pub fn ready(&self) -> Option<Arc<Plan>> {
        if self.texture.is_some() && self.due.is_none() && self.worker.is_none() {
            self.plan.clone()
        } else {
            None
        }
    }

    pub fn invalidate(&mut self) {
        self.plan = None;
        self.side = 0;
        self.schedule(220);
    }

    fn schedule(&mut self, delay_ms: u64) {
        self.due = Some(Instant::now() + Duration::from_millis(delay_ms));
        self.texture = None;
        self.error = None;
        if let Some(worker) = &self.worker {
            worker.stop();
        }
    }

    pub fn tick(
        &mut self,
        ctx: &Context,
        tab: usize,
        book: &Book,
        spec: &PageSpec,
        labels: &LabelSpec,
    ) {
        if let Some(done) = self.worker.as_mut().and_then(Task::poll) {
            self.worker = None;
            // A subsequent change invalidates an in-flight render, even on success.
            if self.due.is_none() {
                match done {
                    Ok(proof) => {
                        self.side = proof.side;
                        self.texture =
                            Some(ctx.load_texture("sheet", proof.image, TextureOptions::LINEAR));
                        self.plan = Some(proof.plan);
                    }
                    Err(e) => self.error = Some(format!("{e:#}")),
                }
            }
        }
        if self.worker.is_some() || tab < 2 {
            return;
        }
        let Some(at) = self.due else { return };
        if at > Instant::now() {
            ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
            return;
        }
        self.due = None;
        if tab != 4 && book.files.is_empty() {
            return;
        }
        if tab == 4 && !labels.use_csv && labels.manual.trim().is_empty() {
            return;
        }
        let input = if let Some(plan) = &self.plan {
            Input::Existing(plan.clone())
        } else if tab == 4 {
            Input::Labels(labels.clone())
        } else {
            Input::Pages(book.clone(), spec.clone(), tab == 2)
        };
        let index = self.side;
        match Task::start(ctx, "Rendering", move |ctl| {
            ctl.check()?;
            input.render(index)
        }) {
            Ok(worker) => self.worker = Some(worker),
            Err(e) => self.error = Some(format!("{e:#}")),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, t: Palette, is_labels: bool) {
        if let Some(plan) = self.plan.clone() {
            let count = plan.sides();
            let mut number = self.side + 1;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().button_padding.x = 7.;
                if ui
                    .add_enabled(number > 1, Button::new("Previous"))
                    .clicked()
                {
                    number -= 1;
                }
                ui.add(DragValue::new(&mut number).range(1..=count));
                ui.label(format!("/ {count}"));
                if ui
                    .add_enabled(number < count, Button::new("Next"))
                    .clicked()
                {
                    number += 1;
                }
                ui.selectable_value(&mut self.zoom, 1., "Fit");
                ui.selectable_value(&mut self.zoom, 2., "2×");
                ui.selectable_value(&mut self.zoom, 4., "4×");
                if is_labels {
                    ui.checkbox(&mut self.guides, "Preview guides");
                }
            });
            if number != self.side + 1 {
                self.side = number - 1;
                self.schedule(0);
                ui.ctx().request_repaint();
            }
            ui.label(p::small(t, plan.stock.description()));
            ui.label(plan.legend(self.side));
        }
        if let Some(error) = &self.error {
            let retry = p::panel(ui, t, |ui| {
                ui.colored_label(t.warning, "Check this layout");
                ui.label(error);
                ui.button("Try again").clicked()
            });
            if retry {
                self.schedule(0);
                ui.ctx().request_repaint();
            }
        } else if self.worker.is_some() || self.due.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Preparing preview…");
            });
        } else if let (Some(plan), Some(texture)) = (&self.plan, &self.texture) {
            let room = ui.available_size().max(vec2(140., 130.));
            let (w, h) = plan.stock.mm();
            let sheet = vec2(w, h);
            let factor = ((room - vec2(28., 26.)) / sheet).min_elem() * self.zoom;
            let size = sheet * factor;
            ScrollArea::both()
                .id_salt(("preview", self.side))
                .show(ui, |ui| {
                    let (frame, _) =
                        ui.allocate_exact_size(size.max(room - Vec2::splat(14.)), Sense::hover());
                    let r = Rect::from_center_size(frame.center(), size);
                    let painter = ui.painter();
                    painter.rect_filled(r.expand(3.), 2, t.line);
                    painter.image(
                        texture.id(),
                        r,
                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                        Color32::WHITE,
                    );
                    if self.guides
                        && let Content::Labels(labels) = &plan.content
                    {
                        for i in 0..labels.sheet.capacity() {
                            let cell = labels.sheet.area(i);
                            let outline = Rect::from_min_size(
                                r.min + vec2(cell.x, cell.y) * factor,
                                vec2(cell.w, cell.h) * factor,
                            );
                            painter.rect_stroke(
                                outline,
                                0,
                                Stroke::new(1_f32, Color32::from_rgb(137, 181, 211)),
                                StrokeKind::Inside,
                            );
                        }
                    }
                });
        } else if is_labels {
            p::empty(
                ui,
                t,
                "\u{e8ec}",
                "Compose a sheet",
                "Add addresses in Manual, or open a CSV and insert its column names. Blue guide lines are not printed.",
            );
        } else {
            p::empty(
                ui,
                t,
                "\u{e8a5}",
                "Open your pages",
                "Drop PDFs and images here. Add more files or reorder them before imposing the pages.",
            );
        }
    }
}
