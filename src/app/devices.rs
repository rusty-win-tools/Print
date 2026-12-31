use crate::{
    printer::{self, Action, Device, JobAction, JobKey, Snapshot},
    worker::Task,
};
use pulse_ui::{self as p, Palette, egui::*};
use std::time::{Duration, Instant};

pub struct Devices {
    data: Snapshot,
    task: Option<Task<Snapshot>>,
    selected_job: Option<JobKey>,
    last: Option<Instant>,
    refresh: bool,
    automatic: bool,
    filter: String,
    error: Option<String>,
}

impl Default for Devices {
    fn default() -> Self {
        Self {
            data: Snapshot::default(),
            task: None,
            selected_job: None,
            last: None,
            refresh: true,
            automatic: true,
            filter: String::new(),
            error: None,
        }
    }
}

impl Devices {
    pub fn refresh(&mut self) {
        self.refresh = true;
    }

    pub fn selected(&self) -> Option<Device> {
        self.data.device().cloned()
    }

    pub fn tick(&mut self, ctx: &Context, live: bool, idle: bool) {
        if let Some(result) = self.task.as_mut().and_then(Task::poll) {
            self.task = None;
            self.last = Some(Instant::now());
            match result {
                Ok(data) => {
                    if data.selected != self.data.selected
                        || !data
                            .jobs
                            .iter()
                            .any(|j| Some(&j.key) == self.selected_job.as_ref())
                    {
                        self.selected_job = None;
                    }
                    self.data = data;
                    self.error = None;
                }
                Err(e) => {
                    self.error = Some(format!("{e:#}"));
                    self.data = Snapshot::default();
                    self.selected_job = None;
                }
            }
        }
        if self.task.is_some() || !idle {
            return;
        }
        let auto = live && self.automatic;
        if auto {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        if self.refresh || (auto && self.last.is_none_or(|t| t.elapsed().as_secs() >= 10)) {
            self.refresh = false;
            let current = self.data.selected.clone();
            match Task::start(ctx, "Reading Windows printers…", move |_| {
                printer::snapshot(current)
            }) {
                Ok(task) => self.task = Some(task),
                Err(e) => {
                    self.last = Some(Instant::now());
                    self.error = Some(format!("Could not start printer refresh: {e:#}"));
                }
            }
        }
    }

    fn select(&mut self, name: String) {
        if self.data.selected.as_deref() != Some(&name) {
            self.data.selected = Some(name);
            self.selected_job = None;
            self.data.jobs.clear();
            self.data.queue_error = None;
            self.refresh = true;
        }
    }

    fn picker(&mut self, ui: &mut Ui) {
        let mut selected = self.data.selected.clone();
        let title = selected.clone().unwrap_or_else(|| {
            if self.data.devices.is_empty() {
                "No printer selected".into()
            } else {
                "Choose printer".into()
            }
        });
        let width = (ui.available_width() - 56.).clamp(150., 540.);
        ui.add_enabled_ui(self.task.is_none() && !self.data.devices.is_empty(), |ui| {
            ComboBox::from_id_salt("queue")
                .width(width)
                .selected_text(title)
                .truncate()
                .show_ui(ui, |ui| {
                    for p in &self.data.devices {
                        ui.selectable_value(&mut selected, Some(p.name.clone()), &p.name);
                    }
                });
        });
        if let Some(name) = selected {
            self.select(name);
        }
    }

    pub fn output_picker(&mut self, ui: &mut Ui, t: Palette) {
        ui.horizontal(|ui| {
            self.picker(ui);
            if self.task.is_some() {
                ui.spinner();
            } else if p::glyph_button(ui, "\u{e72c}", "Refresh printers").clicked() {
                self.refresh = true;
            }
        });
        if let Some(error) = &self.error {
            ui.add(
                Label::new(
                    RichText::new("Printer list unavailable • PDF export is still available")
                        .color(t.warning),
                )
                .truncate(),
            )
            .on_hover_text(error);
        } else if let Some(device) = self.data.device() {
            ui.add(Label::new(p::small(t, &device.status)).truncate())
                .on_hover_text(&device.status);
        }
    }

    fn bar(&mut self, ui: &mut Ui, t: Palette, title: &str) {
        p::header(ui, title, |ui| {
            if ui
                .add_enabled(self.task.is_none(), Button::new("Refresh"))
                .clicked()
            {
                self.refresh();
            }
            ui.checkbox(&mut self.automatic, "Live • 10 s");
        });
        if let Some(task) = &self.task {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(p::small(t, &task.label));
            });
        } else if let Some(last) = self.last {
            ui.label(p::small(
                t,
                format!(
                    "Windows spooler   /   last check {} s ago",
                    last.elapsed().as_secs()
                ),
            ));
        }
        if let Some(e) = &self.error {
            ui.colored_label(t.warning, e);
        }
        if let Some(e) = &self.data.warning {
            ui.colored_label(t.warning, e);
        }
        if self.data.devices.is_empty() && self.task.is_none() && self.error.is_none() {
            p::empty(
                ui,
                t,
                "\u{e749}",
                "No printers installed",
                "Add a printer in Windows Settings, then Refresh. You can still prepare layouts and export PDFs.",
            );
        }
    }

    pub fn printers(
        &mut self,
        ui: &mut Ui,
        t: Palette,
        tab: &mut usize,
    ) -> Option<(String, Action)> {
        self.bar(ui, t, "Printers");
        if self.data.devices.is_empty() {
            return None;
        }
        let count = format!("{} installed", self.data.devices.len());
        p::filter_bar(
            ui,
            t,
            &mut self.filter,
            "Filter name, port or driver",
            &count,
        );
        let mut filter = p::TextFilter::new(&self.filter);
        let mut selected = None;
        let mut command = None;
        fn table<'a>(name: &'a str, status: &'a str, jobs: &'a str) -> [(&'a str, f32, Align); 3] {
            [
                (name, 0.48, Align::Min),
                (status, 0.4, Align::Min),
                (jobs, 0.12, Align::Max),
            ]
        }
        p::row(ui, t, &table("Printer", "Status", "Jobs"), true, false);
        ScrollArea::vertical()
            .id_salt("devices")
            .max_height((ui.available_height() * 0.44).max(110.))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.;
                let mut any = false;
                for device in &self.data.devices {
                    if ![&device.name, &device.port, &device.driver]
                        .iter()
                        .any(|text| filter.matches(text))
                    {
                        continue;
                    }
                    any = true;
                    let name = if device.default {
                        format!("Default • {}", device.name)
                    } else {
                        device.name.clone()
                    };
                    let jobs = device.jobs.to_string();
                    let row = p::row(
                        ui,
                        t,
                        &table(&name, &device.status, &jobs),
                        false,
                        self.data.selected.as_ref() == Some(&device.name),
                    )
                    .on_hover_text(format!(
                        "{}\n{}\n{}",
                        device.name, device.driver, device.status
                    ));
                    if self.task.is_none() && (row.clicked() || row.double_clicked()) {
                        selected = Some(device.name.clone());
                        if row.double_clicked() {
                            *tab = 1;
                        }
                    }
                }
                if !any {
                    ui.label(p::small(t, "No printers match the filter."));
                }
            });
        if let Some(name) = selected {
            self.select(name);
        }
        if let Some(device) = self.data.device() {
            ScrollArea::vertical().id_salt("details").show(ui, |ui| {
                p::panel(ui, t, |ui| {
                    ui.label(p::section(&device.name));
                    ui.horizontal_wrapped(|ui| {
                        if p::primary(ui, t, "Open queue").clicked() {
                            *tab = 1;
                        }
                        ui.add_enabled_ui(self.task.is_none(), |ui| {
                            let toggle = if device.paused {
                                Action::Resume
                            } else {
                                Action::Pause
                            };
                            if ui.button(toggle.title()).clicked() {
                                command = Some((device.name.clone(), toggle));
                            }
                            if ui
                                .add_enabled(!device.default, Button::new("Set as default"))
                                .clicked()
                            {
                                command = Some((device.name.clone(), Action::Default));
                            }
                        });
                    });
                    p::property(ui, t, "Status", &device.status);
                    p::property(ui, t, "Driver", &device.driver);
                    p::property(ui, t, "Port", &device.port);
                    if !device.location.is_empty() {
                        p::property(ui, t, "Location", &device.location);
                    }
                });
            });
        }
        command
    }

    pub fn queue(&mut self, ui: &mut Ui, t: Palette) -> Option<(String, Action)> {
        self.bar(ui, t, "Print queue");
        if self.data.devices.is_empty() {
            return None;
        }
        self.picker(ui);
        let device = self.data.device()?;
        let mut command = None;
        ui.horizontal_wrapped(|ui| {
            let toggle = if device.paused {
                Action::Resume
            } else {
                Action::Pause
            };
            if ui
                .add_enabled(self.task.is_none(), Button::new(toggle.title()))
                .clicked()
            {
                command = Some((device.name.clone(), toggle));
            }
            ui.label(p::small(t, &device.status));
        });
        if let Some(error) = &self.data.queue_error {
            ui.colored_label(t.warning, error);
        } else if self.data.jobs.is_empty() {
            if self.task.is_none() && !self.refresh {
                p::empty(
                    ui,
                    t,
                    "\u{e8a5}",
                    "Queue is empty",
                    "The spooler reports no jobs for this printer.",
                );
            }
        } else {
            fn table<'a>(
                id: &'a str,
                doc: &'a str,
                owner: &'a str,
                status: &'a str,
                pages: &'a str,
            ) -> [(&'a str, f32, Align); 5] {
                [
                    (id, 0.1, Align::Min),
                    (doc, 0.33, Align::Min),
                    (owner, 0.2, Align::Min),
                    (status, 0.22, Align::Min),
                    (pages, 0.15, Align::Max),
                ]
            }
            p::row(
                ui,
                t,
                &table("ID", "Document", "Owner", "Status", "Pages"),
                true,
                false,
            );
            ScrollArea::vertical()
                .id_salt("jobs")
                .max_height((ui.available_height() * 0.48).max(110.))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.;
                    for job in &self.data.jobs {
                        let id = job.key.id.to_string();
                        let pages = if job.pages == 0 {
                            "—".into()
                        } else {
                            format!("{}/{}", job.printed, job.pages)
                        };
                        let fields =
                            table(&id, &job.key.document, &job.key.owner, &job.status, &pages);
                        if p::row(
                            ui,
                            t,
                            &fields,
                            false,
                            self.selected_job.as_ref() == Some(&job.key),
                        )
                        .on_hover_text(format!("{}\n{}", job.key.document, job.status))
                        .clicked()
                        {
                            self.selected_job = Some(job.key.clone());
                        }
                    }
                });
            if let Some(job) = self
                .data
                .jobs
                .iter()
                .find(|j| Some(&j.key) == self.selected_job.as_ref())
            {
                ScrollArea::vertical().id_salt("job-info").show(ui, |ui| {
                    p::panel(ui, t, |ui| {
                        ui.add(Label::new(p::section(&job.key.document)).truncate())
                            .on_hover_text(&job.key.document);
                        ui.horizontal_wrapped(|ui| {
                            let toggle = if job.paused {
                                JobAction::Resume
                            } else {
                                JobAction::Pause
                            };
                            for action in [toggle, JobAction::Restart, JobAction::Cancel] {
                                let op = Action::Job(job.key.clone(), action);
                                if ui
                                    .add_enabled(self.task.is_none(), Button::new(op.title()))
                                    .clicked()
                                {
                                    command = Some((device.name.clone(), op));
                                }
                            }
                        });
                        ui.label(p::small(
                            t,
                            format!(
                                "{}   /   Position {}   /   {}",
                                job.key.owner,
                                job.position,
                                p::bytes(job.bytes.into())
                            ),
                        ));
                        ui.label(p::small(t, &job.key.submitted));
                    });
                });
            } else {
                ui.label(p::small(t, "Select a job for details and controls."));
            }
        }
        command
    }
}
