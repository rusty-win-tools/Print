mod compose;
mod devices;
mod preview;

use crate::{
    document::{self, Book, DOCUMENTS},
    labels::{Csv, LabelSpec, Library, PRESETS_FILE},
    layout::{PageSpec, Plan},
    output,
    printer::{self, Action, Device, JobAction},
    worker::{Control, Task},
};
use anyhow::{Context as _, Result};
use devices::Devices;
use preview::Preview;
use pulse_ui::{self as p, Shell, eframe, egui::*};
use std::{path::PathBuf, sync::Arc};

const TABS: &[(&str, &str)] = &[
    ("\u{e749}", "Printers"),
    ("\u{e8fd}", "Queue"),
    ("\u{e736}", "Booklet"),
    ("\u{e8a5}", "Pages"),
    ("\u{e8ec}", "Labels"),
];

enum Done {
    Loaded(Book, usize),
    ImportedCsv(Csv),
    Exported(PathBuf),
    Printed(i32, String),
    Applied(String),
    SavedLibrary(Library),
}

struct Work {
    task: Task<Done>,
    cancel: bool,
}

enum Confirm {
    Print(Device, Arc<Plan>),
    Apply(String, Action),
    DeletePreset(usize),
    Close,
}

pub struct Print {
    shell: Shell,
    tab: usize,
    devices: Devices,
    book: Book,
    pages: PageSpec,
    labels: LabelSpec,
    library: Library,
    preset_name: String,
    preview: Preview,
    work: Option<Work>,
    confirm: Option<Confirm>,
    error: Option<String>,
    closing: bool,
}

impl Print {
    pub fn new(shell: Shell) -> Self {
        let mut error = None;
        let library = Library::load(&shell.dir.join(PRESETS_FILE)).unwrap_or_else(|e| {
            error = Some(format!(
                "Cannot load sheet presets: {e:#}. Existing settings will not be overwritten."
            ));
            Library::default()
        });
        Self {
            shell,
            tab: 0,
            devices: Devices::default(),
            book: Book::default(),
            pages: PageSpec::default(),
            labels: LabelSpec::default(),
            library,
            preset_name: String::new(),
            preview: Preview::default(),
            work: None,
            confirm: None,
            error,
            closing: false,
        }
    }

    fn blocked(&self) -> bool {
        self.work.is_some() || self.error.is_some() || self.confirm.is_some() || self.closing
    }

    fn start(
        &mut self,
        ctx: &Context,
        label: &str,
        cancel: bool,
        f: impl FnOnce(&Control) -> Result<Done> + Send + 'static,
    ) {
        if self.blocked() {
            self.shell.notice("Finish the current operation first.");
            return;
        }
        match Task::start(ctx, label, f) {
            Ok(task) => self.work = Some(Work { task, cancel }),
            Err(e) => self.error = Some(format!("Cannot start worker: {e:#}")),
        }
    }

    fn poll(&mut self) {
        let Some(result) = self.work.as_mut().and_then(|w| w.task.poll()) else {
            return;
        };
        self.work = None;
        match result {
            Err(e) => {
                self.error = Some(format!("{e:#}"));
                self.devices.refresh();
            }
            Ok(Done::Loaded(book, tab)) => {
                self.book = book;
                self.pages.range.clear();
                self.tab = tab;
                self.preview.invalidate();
                self.shell.notice(format!(
                    "{} pages ready. Check the file order before printing.",
                    self.book.count()
                ));
            }
            Ok(Done::ImportedCsv(csv)) => {
                self.labels.template = csv
                    .headers
                    .iter()
                    .take(3)
                    .map(|h| format!("{{{h}}}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                self.labels.csv = Some(Arc::new(csv));
                self.labels.use_csv = true;
                self.tab = 4;
                self.preview.invalidate();
            }
            Ok(Done::Exported(path)) => self
                .shell
                .notice(format!("PDF saved to {}", path.display())),
            Ok(Done::Printed(job, device)) => {
                self.shell.notice(format!(
                    "Submitted job #{job} to {device}. Check Queue for status."
                ));
                self.devices.refresh();
            }
            Ok(Done::Applied(action)) => {
                self.shell
                    .notice(format!("{action} • command accepted by Windows"));
                self.devices.refresh();
            }
            Ok(Done::SavedLibrary(library)) => {
                self.library = library;
                self.preset_name.clear();
                self.shell.notice("Sheet presets saved.");
            }
        }
    }

    fn save_library(&mut self, ctx: &Context, next: Library) {
        let path = self.shell.dir.join(PRESETS_FILE);
        let previous = self.library.clone();
        self.start(ctx, "Saving presets…", false, move |_| {
            next.save(&path, &previous)
                .context("Could not save sheet presets")?;
            Ok(Done::SavedLibrary(next))
        });
    }

    fn import(&mut self, ctx: &Context, paths: Vec<PathBuf>, append: bool) {
        if self.blocked() {
            self.shell
                .notice("Finish the current operation, then drop again.");
            return;
        }
        if paths.len() == 1 && document::extension(&paths[0]) == "csv" {
            self.start(ctx, "Reading address data…", false, move |_| {
                let path = &paths[0];
                let bytes =
                    document::read(path, 2 << 20).context("Cannot read CSV (2 MiB maximum)")?;
                Ok(Done::ImportedCsv(Csv::parse(
                    document::filename(path),
                    &bytes,
                )?))
            });
        } else if paths
            .iter()
            .all(|p| DOCUMENTS.contains(&document::extension(p).as_str()))
        {
            let previous = if append {
                self.book.clone()
            } else {
                Book::default()
            };
            let tab = if self.tab == 3 { 3 } else { 2 };
            self.start(ctx, "Opening documents…", true, move |ctl| {
                Ok(Done::Loaded(previous.append(paths, ctl)?, tab))
            });
        } else {
            self.error = Some("Drop PDFs and supported images together, or open one UTF-8 CSV separately for labels.".into());
        }
    }

    fn pick(&mut self, ctx: &Context, append: bool) {
        if let Some(paths) = rfd::FileDialog::new()
            .add_filter("PDF and images", DOCUMENTS)
            .pick_files()
        {
            self.import(ctx, paths, append);
        }
    }

    fn pick_csv(&mut self, ctx: &Context) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Label records", &["csv"])
            .pick_file()
        {
            self.import(ctx, vec![path], false);
        }
    }

    fn export(&mut self, ctx: &Context) {
        let Some(plan) = self.preview.ready() else {
            self.shell
                .notice("Wait for a valid layout preview before exporting.");
            return;
        };
        let Some(mut path) = rfd::FileDialog::new()
            .set_file_name(format!("{}.pdf", plan.title()))
            .add_filter("PDF document", &["pdf"])
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("pdf");
        }
        self.start(ctx, "Creating PDF…", true, move |ctl| {
            output::export(&plan, &path, ctl)
                .with_context(|| format!("Could not save {}", path.display()))?;
            Ok(Done::Exported(path))
        });
    }

    fn request_print(&mut self) {
        if let (Some(plan), Some(device)) = (self.preview.ready(), self.devices.selected()) {
            self.confirm = Some(Confirm::Print(device, plan));
        } else {
            self.shell
                .notice("Choose a printer and wait for a valid layout preview.");
        }
    }

    fn execute(&mut self, ctx: &Context, confirmed: Confirm) {
        match confirmed {
            Confirm::Print(device, plan) => {
                self.start(ctx, "Checking printer and paper…", true, move |ctl| {
                    let id = printer::print(&device, &plan, ctl).with_context(|| format!(
                        "Could not complete printing to {}. Check the queue before retrying; previously sent sides may still print.", device.name))?;
                    Ok(Done::Printed(id, device.name))
                });
            }
            Confirm::Apply(name, command) => {
                self.start(ctx, "Sending command to Windows…", false, move |_| {
                    let title = command.title();
                    command
                        .apply(&name)
                        .with_context(|| format!("{name} • {title}"))?;
                    Ok(Done::Applied(title.into()))
                });
            }
            Confirm::DeletePreset(i) => {
                let mut next = self.library.clone();
                next.presets.remove(i);
                self.save_library(ctx, next);
            }
            Confirm::Close => {
                self.closing = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    fn dialogs(&mut self, ctx: &Context) {
        let t = self.shell.t;
        if let Some(work) = &mut self.work {
            Modal::new("work".into()).frame(p::card(t)).show(ctx, |ui| {
                ui.set_width(410.);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(&work.task.label);
                });
                if work.cancel && ui.button("Cancel operation").clicked() {
                    work.cancel = false;
                    work.task.stop();
                    work.task.label = "Waiting for current step to stop…".into();
                }
            });
            return;
        }
        if let Some(message) = &self.error {
            if p::dialog(ctx, t, "Could not complete", |ui| {
                ScrollArea::vertical().max_height(290.).show(ui, |ui| {
                    ui.label(message);
                });
                ui.button("OK").clicked()
            }) {
                self.error = None;
            }
            return;
        }
        let Some(action) = &self.confirm else { return };
        let (title, text, verb) = match action {
            Confirm::Print(device, plan) => (
                "Send to Windows printer?",
                format!("{}\n{}\n{} • {} sides on {} sheets • one copy\n{}\n\nCheck the stock and driver defaults. Hardware margins can clip content. Once sent, pages may print even if you stop the job.",
                    device.name, device.status, plan.title(), plan.sides(), plan.sheets(), plan.stock.description()),
                "Print now",
            ),
            Confirm::Apply(name, command) => {
                let detail = match command {
                    Action::Default => "Changes your Windows default printer for other applications too.".into(),
                    Action::Pause => "This affects all users of this queue. A page already in the printer may finish.".into(),
                    Action::Resume => "Waiting documents, including other users' jobs, may begin printing.".into(),
                    Action::Job(job, op) => format!("Job #{} • {}\nOwner: {}\n{}\n\n{}", job.id, job.document,
                        job.owner, job.submitted, match op {
                            JobAction::Cancel => "Removes this job from the queue. Sent pages cannot be recalled.",
                            JobAction::Pause => "Pages already sent to the printer may finish.",
                            JobAction::Resume => "This job may begin printing immediately.",
                            JobAction::Restart => "This may print previously completed pages again.",
                        }),
                };
                ("Change Windows printing?", format!("{name}\n\n{detail}"), command.title())
            }
            Confirm::DeletePreset(i) => ("Remove sheet preset?", self.library.presets[*i].name.clone(), "Remove"),
            Confirm::Close => ("Discard label contents?", "Text, address data and merge fields are in memory only. Cancel and export a PDF first if needed.".into(), "Discard"),
        };
        let mut yes = false;
        if p::dialog(ctx, t, title, |ui| {
            ScrollArea::vertical().max_height(290.).show(ui, |ui| {
                ui.label(text);
            });
            ui.horizontal(|ui| {
                let cancel = ui.button("Go back").clicked();
                yes = p::primary(ui, t, verb).clicked();
                yes || cancel
            })
            .inner
        }) && let Some(command) = self.confirm.take()
            && yes
        {
            self.execute(ctx, command);
        }
    }

    fn shortcuts(&mut self, ctx: &Context) {
        if self.blocked()
            || Popup::is_any_open(ctx)
            || ctx.memory(|m| m.top_modal_layer().is_some())
        {
            return;
        }
        let ctrl = |key| ctx.input(|i| i.modifiers.ctrl && !i.modifiers.alt && i.key_pressed(key));
        if ctrl(Key::O) {
            if self.tab == 4 {
                self.pick_csv(ctx);
            } else {
                self.pick(ctx, false);
            }
        } else if ctrl(Key::S) && self.tab >= 2 {
            self.export(ctx);
        } else if ctrl(Key::P) && self.tab >= 2 {
            self.request_print();
        } else if ctx.input(|i| i.key_pressed(Key::F5)) {
            self.devices.refresh();
        }
    }

    fn layout(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let ready = self.preview.ready().is_some();
        p::header(ui, TABS[self.tab].1, |ui| {
            ui.add_enabled_ui(ready && self.devices.selected().is_some(), |ui| {
                if p::primary(ui, t, "Print…").clicked() {
                    self.request_print();
                }
            });
            if ui.add_enabled(ready, Button::new("Export PDF…")).clicked() {
                self.export(ui.ctx());
            }
        });
        self.devices.output_picker(ui, t);
        self.preview.show(ui, t, self.tab == 4);
    }
}

impl eframe::App for Print {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll();
        if !self.closing && ctx.input(|i| i.viewport().close_requested()) {
            if self.blocked() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            } else if !self.labels.manual.trim().is_empty() || self.labels.csv.is_some() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.confirm = Some(Confirm::Close);
            }
        }
        let dropped = p::dropped(ctx);
        if !dropped.is_empty() {
            self.import(ctx, dropped, true);
        }
        self.shortcuts(ctx);
        let previous = self.tab;
        self.shell.nav(
            ctx,
            &mut self.tab,
            TABS,
            "F5   Refresh\nCtrl+O   Open\nCtrl+S   Export PDF\nCtrl+P   Print",
        );
        if previous != self.tab {
            self.preview.invalidate();
        }
        let t = self.shell.t;
        if self.tab >= 2 {
            SidePanel::left("composition")
                .resizable(false)
                .exact_width(310.)
                .frame(Frame::NONE.fill(t.panel).inner_margin(Margin::same(14)))
                .show(ctx, |ui| {
                    ui.add_enabled_ui(!self.blocked(), |ui| {
                        ScrollArea::vertical()
                            .id_salt(("setup", self.tab))
                            .show(ui, |ui| self.options(ui));
                    });
                });
        }
        self.preview
            .tick(ctx, self.tab, &self.book, &self.pages, &self.labels);
        self.devices.tick(ctx, self.tab < 2, !self.blocked());
        p::body(t).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 7.;
            ui.add_enabled_ui(!self.blocked(), |ui| {
                let action = match self.tab {
                    0 => self.devices.printers(ui, t, &mut self.tab),
                    1 => self.devices.queue(ui, t),
                    _ => {
                        self.layout(ui);
                        None
                    }
                };
                if let Some((name, command)) = action {
                    self.confirm = Some(Confirm::Apply(name, command));
                }
            });
        });
        self.dialogs(ctx);
        self.shell.finish(ctx);
    }
}
