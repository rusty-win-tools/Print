use super::{Confirm, Print};
use crate::{
    labels::{MAX_LABELS, Preset, STOCKS},
    layout::{Duplex, Paper},
};
use pulse_ui::{self as p, egui::*};

fn paper(ui: &mut Ui, selected: &mut Paper) {
    ui.horizontal(|ui| {
        for size in [Paper::A4, Paper::Letter] {
            ui.selectable_value(selected, size, size.name());
        }
    });
}

fn mm(ui: &mut Ui, label: &str, value: &mut f32, max: f32) {
    ui.label(label);
    ui.add(
        DragValue::new(value)
            .range(0.0..=max)
            .speed(0.1)
            .max_decimals(4)
            .suffix(" mm"),
    );
    ui.end_row();
}

impl Print {
    pub(super) fn options(&mut self, ui: &mut Ui) {
        ui.set_min_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 7.;
        ui.spacing_mut().button_padding.x = 8.;
        if self.tab == 4 {
            let before = self.labels.clone();
            self.label_options(ui);
            if before != self.labels {
                self.preview.invalidate();
            }
        } else {
            let before = self.pages.clone();
            self.document_options(ui);
            if before != self.pages {
                self.preview.invalidate();
            }
        }
    }

    fn document_options(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        ui.label(p::section("Documents"));
        ui.horizontal(|ui| {
            if p::primary(ui, t, "Open…").clicked() {
                self.pick(ui.ctx(), false);
            }
            if ui.button("Add…").clicked() {
                self.pick(ui.ctx(), true);
            }
        });
        ui.label(p::small(t, "PDF, JPEG, PNG, BMP, WebP or TIFF"));
        if !self.book.files.is_empty() {
            let n = self.book.files.len();
            ui.label(p::small(
                t,
                format!("{n} files  /  {} pages", self.book.count()),
            ));
            let mut change = None;
            let mut first = 1;
            ScrollArea::vertical()
                .id_salt("files")
                .max_height(164.)
                .show(ui, |ui| {
                    for (i, source) in self.book.files.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let width = (ui.available_width() - 132.).max(76.);
                            let pages = if source.count == 1 {
                                first.to_string()
                            } else {
                                format!("{}–{}", first, first + source.count - 1)
                            };
                            ui.allocate_ui(vec2(width, 36.), |ui| {
                                ui.set_min_width(width);
                                ui.add(Label::new(format!("{pages}  {}", source.name)).truncate())
                                    .on_hover_text(&source.name);
                            });
                            if ui
                                .add_enabled(i > 0, Button::new("↑"))
                                .on_hover_text("Move earlier")
                                .clicked()
                            {
                                change = Some((i, Some(i - 1)));
                            }
                            if ui
                                .add_enabled(i + 1 < n, Button::new("↓"))
                                .on_hover_text("Move later")
                                .clicked()
                            {
                                change = Some((i, Some(i + 1)));
                            }
                            if ui.button("×").on_hover_text("Remove from layout").clicked() {
                                change = Some((i, None));
                            }
                        });
                        first += source.count;
                    }
                });
            if let Some((i, destination)) = change {
                if let Some(j) = destination {
                    self.book.files.swap(i, j);
                } else {
                    self.book.files.remove(i);
                }
                self.pages.range.clear();
                self.preview.invalidate();
            }
        }
        ui.separator();
        ui.label(p::section("Page layout"));
        paper(ui, &mut self.pages.paper);
        ui.label(p::small(t, "Pages • blank means all"));
        ui.add(
            TextEdit::singleline(&mut self.pages.range)
                .hint_text("1,3-7,10")
                .char_limit(1024)
                .desired_width(f32::INFINITY),
        );
        ui.horizontal(|ui| {
            ui.label("Margin per page");
            ui.add(
                DragValue::new(&mut self.pages.margin)
                    .range(0.0..=35.0)
                    .speed(0.5)
                    .suffix(" mm"),
            );
        });
        if self.tab == 2 {
            ui.checkbox(&mut self.pages.right_binding, "Bind on right");
            ui.checkbox(&mut self.pages.fold_mark, "Print fold marks");
            ui.label(p::small(t, "Two pages per side. Blanks pad the last signature. Print landscape duplex, flip on the short edge and fold the stack."));
        } else {
            ui.label(p::small(t, "Pages per side"));
            ui.horizontal(|ui| {
                for n in [1, 2, 4] {
                    ui.selectable_value(&mut self.pages.nup, n, format!("{n} up"));
                }
            });
            ComboBox::from_id_salt("duplex")
                .selected_text(self.pages.duplex.name())
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for d in [Duplex::Single, Duplex::Long, Duplex::Short] {
                        ui.selectable_value(&mut self.pages.duplex, d, d.name());
                    }
                });
            ui.label(p::small(
                t,
                "Each page fits inside its slot without cropping. Two-up uses landscape paper.",
            ));
        }
    }

    fn label_options(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        ui.label(p::section("Label contents"));
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.labels.use_csv, false, "Manual");
            ui.selectable_value(&mut self.labels.use_csv, true, "CSV");
            if ui.button("Open CSV…").clicked() {
                self.pick_csv(ui.ctx());
            }
        });
        if self.labels.use_csv {
            if let Some(csv) = &self.labels.csv {
                ui.label(p::small(
                    t,
                    format!("{} • {} rows", csv.name, csv.rows.len()),
                ));
                ui.menu_button("Append column", |ui| {
                    for field in &csv.headers {
                        if ui.button(field).clicked() {
                            if self.labels.template.len() + field.len() + 2 <= 4096 {
                                self.labels.template.push_str(&format!("{{{field}}}"));
                            } else {
                                self.shell.notice("Template is full.");
                            }
                            ui.close();
                        }
                    }
                });
                ui.add(
                    TextEdit::multiline(&mut self.labels.template)
                        .desired_width(f32::INFINITY)
                        .desired_rows(4)
                        .char_limit(4096),
                );
                ui.label(p::small(
                    t,
                    "One label per row. Use {Column} fields or {{ and }} for literal braces.",
                ));
            } else {
                ui.label(p::small(t, "Choose a UTF-8 CSV with column headers."));
            }
        } else {
            ui.add(
                TextEdit::multiline(&mut self.labels.manual)
                    .desired_width(f32::INFINITY)
                    .desired_rows(5)
                    .char_limit(32_768)
                    .hint_text("Name\nStreet\nCity"),
            );
            ui.label(p::small(t, "Leave a blank line between labels."));
        }
        let max = self.labels.sheet.capacity().max(1);
        Grid::new("label-options")
            .num_columns(2)
            .spacing(vec2(14., 5.))
            .show(ui, |ui| {
                ui.label("First position");
                ui.add(
                    DragValue::new(&mut self.labels.first)
                        .range(1..=max)
                        .suffix(format!(" / {max}")),
                );
                ui.end_row();
                ui.label("Copies each");
                ui.add(DragValue::new(&mut self.labels.copies).range(1..=MAX_LABELS));
                ui.end_row();
                ui.label("Text size");
                ui.add(
                    DragValue::new(&mut self.labels.font_pt)
                        .speed(0.5)
                        .range(6.0..=48.0)
                        .suffix(" pt"),
                );
                ui.end_row();
            });
        ui.checkbox(&mut self.labels.center, "Center text");
        ui.checkbox(&mut self.labels.borders, "Print label borders");
        ui.separator();
        ui.label(p::section("Sheet stock"));
        ui.menu_button("Choose preset…", |ui| {
            for (name, sheet) in STOCKS {
                if ui.button(name).clicked() {
                    self.labels.sheet = sheet;
                    self.labels.first = 1;
                    ui.close();
                }
            }
            if !self.library.presets.is_empty() {
                ui.separator();
            }
            for preset in &self.library.presets {
                if ui.button(&preset.name).clicked() {
                    self.labels.sheet = preset.sheet;
                    self.labels.first = 1;
                    ui.close();
                }
            }
        });
        let stock = &mut self.labels.sheet;
        ui.label(p::small(
            t,
            format!(
                "{} • {} × {} • {} × {} mm",
                stock.paper.name(),
                stock.columns,
                stock.rows,
                stock.width,
                stock.height
            ),
        ));
        ui.collapsing("Customize dimensions", |ui| {
            paper(ui, &mut stock.paper);
            Grid::new("dimensions")
                .num_columns(2)
                .spacing(vec2(8., 4.))
                .show(ui, |ui| {
                    ui.label("Columns");
                    ui.add(DragValue::new(&mut stock.columns).range(1..=12));
                    ui.end_row();
                    ui.label("Rows");
                    ui.add(DragValue::new(&mut stock.rows).range(1..=30));
                    ui.end_row();
                    mm(ui, "Left", &mut stock.left, 216.);
                    mm(ui, "Top", &mut stock.top, 297.);
                    mm(ui, "Width", &mut stock.width, 216.);
                    mm(ui, "Height", &mut stock.height, 297.);
                    mm(ui, "Pitch X", &mut stock.pitch_x, 216.);
                    mm(ui, "Pitch Y", &mut stock.pitch_y, 297.);
                });
            ui.label(p::small(
                t,
                "Pitch measures from one label origin to the next.",
            ));
        });
        if let Err(error) = stock.validate() {
            ui.colored_label(t.warning, error.to_string());
        }
        ui.collapsing("Save or remove a preset", |ui| {
            ui.add(
                TextEdit::singleline(&mut self.preset_name)
                    .desired_width(f32::INFINITY)
                    .char_limit(60)
                    .hint_text("New sheet name"),
            );
            if ui.button("Save new preset").clicked() {
                let mut next = self.library.clone();
                next.presets.push(Preset {
                    name: self.preset_name.trim().into(),
                    sheet: self.labels.sheet,
                });
                self.save_library(ui.ctx(), next);
            }
            ui.label(p::small(t, "Only sheet geometry is saved, not label text."));
            for (i, preset) in self.library.presets.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.button("Remove").clicked() {
                        self.confirm = Some(Confirm::DeletePreset(i));
                    }
                    ui.add(Label::new(&preset.name).truncate())
                        .on_hover_text(&preset.name);
                });
            }
        });
    }
}
