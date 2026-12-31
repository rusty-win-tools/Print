use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{ImageFormat, Rgb};
use print_core::{
    document::{self, Book},
    labels::{self, Csv, LabelSpec, Library, Preset, STOCKS, Sheet},
    layout::{Content, Duplex, PageSpec, Paper, Plan},
    output,
    printer::{self, Action, Device, JobAction, Snapshot},
    render::{PREVIEW_DPI, Renderer},
    worker::Control,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::Arc,
    thread,
};

#[derive(Default)]
pub struct Engine {
    book: Book,
    paths: Vec<PathBuf>,
    csv: Option<Arc<Csv>>,
    presets: Option<Library>,
    plan: Option<Arc<Plan>>,
    revision: u64,
    devices: Snapshot,
    prompt: Option<(u64, Operation)>,
    prompt_id: u64,
    output: Option<Output>,
}

struct Output {
    control: Arc<Control>,
    worker: thread::JoinHandle<Result<Outcome>>,
}

enum Outcome {
    Published(String),
    Loaded(Book, Vec<PathBuf>),
}

enum Operation {
    Send(Device, Arc<Plan>),
    Change(Device, Action),
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Command {
    Import {
        paths: Vec<PathBuf>,
        append: bool,
    },
    Open {
        paths: Vec<PathBuf>,
        append: bool,
    },
    Arrange {
        index: usize,
        target: Option<usize>,
    },
    Csv {
        path: PathBuf,
    },
    ForgetCsv,
    Stocks,
    NewStock {
        name: String,
        sheet: Sheet,
    },
    RemoveStock {
        index: usize,
    },
    Preview {
        settings: Settings,
        guides: Option<bool>,
    },
    Side {
        revision: u64,
        index: usize,
        guides: Option<bool>,
    },
    Export {
        revision: u64,
        path: PathBuf,
    },
    Devices {
        name: Option<String>,
    },
    Prepare {
        name: String,
        command: String,
        job: Option<usize>,
        revision: Option<u64>,
    },
    Confirm {
        prompt: u64,
    },
    Decline,
    Progress,
    Cancel,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Settings {
    Documents {
        booklet: bool,
        paper: Paper,
        range: String,
        margin: f32,
        right: bool,
        fold: bool,
        nup: usize,
        duplex: usize,
    },
    Labels {
        sheet: Sheet,
        text: String,
        csv: bool,
        first: usize,
        copies: usize,
        size: f32,
        center: bool,
        borders: bool,
    },
}

impl Drop for Engine {
    fn drop(&mut self) {
        if let Some(output) = self.output.take() {
            output.control.stop();
            let _ = output.worker.join();
        }
    }
}

fn validate_documents(paths: &[PathBuf], existing: usize) -> Result<()> {
    ensure!(
        !paths.is_empty() && existing + paths.len() <= 64,
        "Choose 1–64 local documents in total."
    );
    ensure!(
        paths.iter().all(|p| crate::store::local(p)
            && document::DOCUMENTS.contains(&document::extension(p).as_str())),
        "Choose local PDFs or images together, or one UTF-8 CSV separately."
    );
    Ok(())
}

fn load_documents(
    book: Book,
    mut previous: Vec<PathBuf>,
    paths: Vec<PathBuf>,
    ctl: &Control,
) -> Result<Outcome> {
    validate_documents(&paths, book.files.len())?;
    for path in &paths {
        ctl.check()?;
        if document::extension(path) == "pdf" {
            continue;
        }
        let mut header = Vec::new();
        File::open(path)?.take(32).read_to_end(&mut header)?;
        ensure!(
            image::guess_format(&header)? == ImageFormat::from_path(path)?,
            "Image content does not match the extension of {}.",
            document::filename(path)
        );
    }
    previous.extend(paths.iter().cloned());
    Ok(Outcome::Loaded(book.append(paths, ctl)?, previous))
}

fn render(plan: &Plan, revision: u64, index: usize, guides: bool) -> Result<Value> {
    ensure!(index < plan.sides(), "Choose an existing side.");
    let mut image = Renderer::new(plan).side(index, PREVIEW_DPI)?;
    // Guides exist on the preview bitmap only; exports and GDI render a fresh sheet.
    if guides && let Content::Labels(labels) = &plan.content {
        let (width, height) = plan.stock.mm();
        let (w, h) = image.dimensions();
        let x = |n: f32| ((n / width * w as f32).round() as u32).min(w - 1);
        let y = |n: f32| ((n / height * h as f32).round() as u32).min(h - 1);
        let guide = Rgb([118, 173, 216]);
        for cell in 0..labels.sheet.capacity() {
            if labels.borders && labels.at(index, cell).is_some() {
                continue;
            }
            let area = labels.sheet.area(cell);
            let (left, top, right, bottom) =
                (x(area.x), y(area.y), x(area.x + area.w), y(area.y + area.h));
            for col in left..=right {
                image.put_pixel(col, top, guide);
                image.put_pixel(col, bottom, guide);
            }
            for row in top..=bottom {
                image.put_pixel(left, row, guide);
                image.put_pixel(right, row, guide);
            }
        }
    }
    let slots = match &plan.content {
        Content::Documents(layout) => layout.order[index]
            .iter()
            .map(|&number| {
                if let Some(page) = number {
                    let (file, local) = layout.book.locate(page)?;
                    Ok(format!(
                        "{} · page {}",
                        layout.book.files[file].name,
                        local + 1
                    ))
                } else {
                    Ok("Blank".to_owned())
                }
            })
            .collect::<Result<Vec<_>>>()?,
        Content::Labels(_) => vec![],
    };
    let mut data = Cursor::new(Vec::new());
    image.write_to(&mut data, ImageFormat::Png)?;
    Ok(json!({"image":STANDARD.encode(data.into_inner()),"info":{
        "revision":revision, "side":index, "sides":plan.sides(), "sheets":plan.sheets(),
        "stock":plan.stock.description(),"title":plan.title(),"legend":plan.legend(index),"slots":slots
    }}))
}

fn spooler(snapshot: &Snapshot) -> Value {
    let devices: Vec<_> = snapshot
        .devices
        .iter()
        .map(|d| {
            json!({
                "name":d.name,"port":d.port,"driver":d.driver,"location":d.location,
                "status":d.status,"paused":d.paused,"default":d.default,"jobs":d.jobs
            })
        })
        .collect();
    let jobs: Vec<_> = snapshot.jobs.iter().map(|j| json!({
        "id":j.key.id,"owner":j.key.owner,"document":j.key.document,"submitted":j.key.submitted,
        "status":j.status,"position":j.position,"pages":j.pages,"printed":j.printed,
        "bytes":j.bytes,"paused":j.paused
    })).collect();
    json!({"devices":devices,"selected":snapshot.selected,"warning":snapshot.warning,"queueError":snapshot.queue_error,"jobs":jobs})
}

fn recheck(device: &Device) -> Result<()> {
    let refreshed = printer::snapshot(Some(device.name.clone()))?;
    ensure!(
        refreshed
            .device()
            .is_some_and(|d| d.driver == device.driver && d.port == device.port),
        "The selected printer changed. Refresh and review it before proceeding."
    );
    Ok(())
}

fn stocks(library: &Library) -> Value {
    let mut items: Vec<_> = STOCKS
        .iter()
        .map(|(name, sheet)| json!({"name":name,"sheet":sheet}))
        .collect();
    items.extend(
        library
            .presets
            .iter()
            .enumerate()
            .map(|(index, p)| json!({"name":p.name,"sheet":p.sheet,"custom":index})),
    );
    Value::Array(items)
}

impl Engine {
    fn load_csv(&mut self, path: &Path) -> Result<Value> {
        ensure!(
            crate::store::local(path) && document::extension(path) == "csv",
            "Choose a local .csv file."
        );
        let csv = Csv::parse(document::filename(path), &document::read(path, 2 << 20)?)?;
        let data = json!({"busy":false,"kind":"csv","headers":csv.headers,"name":csv.name,"count":csv.rows.len()});
        self.csv = Some(Arc::new(csv));
        self.plan = None;
        Ok(data)
    }

    fn files(&mut self) -> Value {
        self.plan = None;
        let mut first = 1;
        let files: Vec<_> = self
            .book
            .files
            .iter()
            .map(|f| {
                let item = json!({"name":f.name,"first":first,"last":first+f.count-1});
                first += f.count;
                item
            })
            .collect();
        json!({"busy":false,"kind":"documents","files":files,"count":self.book.count()})
    }

    fn preview(&mut self, settings: Settings, guides: bool) -> Result<Value> {
        self.plan = None;
        let plan = match settings {
            Settings::Documents {
                booklet,
                paper,
                range,
                margin,
                right,
                fold,
                nup,
                duplex,
            } => {
                ensure!(range.len() <= 1024, "Use a shorter page selection.");
                let duplex = *[Duplex::Single, Duplex::Long, Duplex::Short]
                    .get(duplex)
                    .context("Choose a duplex mode.")?;
                Plan::documents(
                    self.book.clone(),
                    &PageSpec {
                        paper,
                        range,
                        margin,
                        nup,
                        duplex,
                        right_binding: right,
                        fold_mark: fold,
                    },
                    booklet,
                )?
            }
            Settings::Labels {
                sheet,
                text,
                csv,
                first,
                copies,
                size,
                center,
                borders,
            } => {
                ensure!(
                    text.chars().count() <= if csv { 4096 } else { 32_768 },
                    "Label text is too long."
                );
                let mut spec = LabelSpec {
                    sheet,
                    use_csv: csv,
                    csv: self.csv.clone(),
                    first,
                    copies,
                    font_pt: size,
                    center,
                    borders,
                    ..LabelSpec::default()
                };
                if csv {
                    spec.template = text;
                } else {
                    spec.manual = text;
                }
                Plan::labels(&spec)?
            }
        };
        self.revision += 1;
        let result = render(&plan, self.revision, 0, guides)?;
        self.plan = Some(Arc::new(plan));
        Ok(result)
    }

    fn reviewed(&self, revision: u64) -> Result<Arc<Plan>> {
        ensure!(
            revision == self.revision,
            "Layout changed. Review another preview first."
        );
        self.plan.clone().context("Build a valid preview first.")
    }

    fn begin(
        &mut self,
        work: impl FnOnce(&Control) -> Result<Outcome> + Send + 'static,
    ) -> Result<Value> {
        let control = Arc::new(Control::default());
        let ctl = control.clone();
        let worker = thread::Builder::new()
            .name("Print layout".to_owned())
            .spawn(move || work(&ctl))?;
        self.output = Some(Output { control, worker });
        Ok(json!({"busy":true}))
    }

    fn poll(&mut self) -> Result<Value> {
        let job = self.output.as_ref().context("No output in progress.")?;
        if !job.worker.is_finished() {
            return Ok(json!({"busy":true,"message":job.control.status()}));
        }
        self.finish()
    }

    fn finish(&mut self) -> Result<Value> {
        let job = self.output.take().context("No operation in progress.")?;
        let outcome = job.worker.join().map_err(|_| {
            anyhow::anyhow!(
                "Task interrupted. Check the queue or destination before retrying output."
            )
        })??;
        if matches!(outcome, Outcome::Loaded(..)) {
            job.control.check()?;
        }
        Ok(self.complete(outcome))
    }

    fn complete(&mut self, outcome: Outcome) -> Value {
        match outcome {
            Outcome::Published(message) => json!({"busy":false,"message":message}),
            Outcome::Loaded(book, paths) => {
                self.book = book;
                self.paths = paths;
                self.files()
            }
        }
    }

    fn prepare(
        &mut self,
        name: String,
        command: &str,
        job: Option<usize>,
        revision: Option<u64>,
    ) -> Result<Value> {
        let device = self
            .devices
            .device()
            .filter(|p| p.name == name)
            .context("Select an installed printer first.")?
            .clone();
        let (operation, title, detail, accept) = if command == "print" {
            let plan = self.reviewed(revision.context("Review the preview first.")?)?;
            let detail = format!(
                "{}\n{}\n{} · {} sides on {} sheets · one copy\n{}\n\nCheck stock and hardware margins. Pages sent to a printer may still print after cancellation.",
                device.name,
                device.status,
                plan.title(),
                plan.sides(),
                plan.sheets(),
                plan.stock.description()
            );
            (
                Operation::Send(device, plan),
                "Send to Windows printer?",
                detail,
                "Print now",
            )
        } else {
            let (action, effect) = match command {
                "default" => (
                    Action::Default,
                    "Changes the Windows default printer for other applications too.".to_owned(),
                ),
                "pause_queue" => (
                    Action::Pause,
                    "Pauses the entire queue for all users. Sent pages may still print.".to_owned(),
                ),
                "resume_queue" => (
                    Action::Resume,
                    "Other users’ waiting documents may start printing immediately.".to_owned(),
                ),
                _ => {
                    let (action, effect) = match command {
                        "pause_job" => {
                            (JobAction::Pause, "Pages already sent may finish printing.")
                        }
                        "resume_job" => (
                            JobAction::Resume,
                            "This job may begin printing immediately.",
                        ),
                        "restart_job" => (
                            JobAction::Restart,
                            "Previously printed pages may be printed again.",
                        ),
                        "cancel_job" => (
                            JobAction::Cancel,
                            "This removes the job. Pages already sent cannot be recalled.",
                        ),
                        _ => bail!("Choose a printer command."),
                    };
                    let job = self
                        .devices
                        .jobs
                        .get(job.context("Choose a job.")?)
                        .context("Queue changed. Refresh first.")?;
                    let detail = format!(
                        "Job #{} · {}\nOwner: {}\n{}\n\n{effect}",
                        job.key.id, job.key.document, job.key.owner, job.key.submitted
                    );
                    (Action::Job(job.key.clone(), action), detail)
                }
            };
            let verb = action.title();
            (
                Operation::Change(device, action),
                "Change Windows printing?",
                format!("{name}\n\n{effect}"),
                verb,
            )
        };
        self.prompt_id += 1;
        self.prompt = Some((self.prompt_id, operation));
        Ok(json!({"prompt":self.prompt_id,"title":title,"detail":detail,"accept":accept}))
    }

    fn confirm(&mut self, id: u64) -> Result<Value> {
        let (_, operation) = self
            .prompt
            .take()
            .filter(|(key, _)| *key == id)
            .context("Confirmation expired. Review it again.")?;
        match operation {
            Operation::Send(device, plan) => self.begin(move |ctl| {
                ctl.update("Checking selected printer and stock…");
                recheck(&device)?;
                let job = printer::print(&device, &plan, ctl).with_context(|| format!(
                    "Could not complete printing to {}. Check the queue before retrying; previously sent sides may still print.", device.name))?;
                Ok(Outcome::Published(format!("Submitted job #{job} to {}. Check the queue to verify progress.", device.name)))
            }),
            Operation::Change(device, action) => {
                recheck(&device)?;
                let title = action.title();
                action.apply(&device.name)?;
                Ok(json!({"busy":false,"message":format!("{title} request sent to Windows.")}))
            }
        }
    }

    fn change_stock(&mut self, new: Option<Preset>, remove: Option<usize>) -> Result<Value> {
        let prior = self
            .presets
            .as_ref()
            .context("Load the sheet list first.")?;
        let mut updated = prior.clone();
        if let Some(index) = remove {
            ensure!(index < updated.presets.len(), "Select a custom preset.");
            updated.presets.remove(index);
        }
        if let Some(preset) = new {
            updated.presets.push(preset);
        }
        updated.save(&crate::data_dir()?.join(labels::PRESETS_FILE), prior)?;
        let data = stocks(&updated);
        self.presets = Some(updated);
        Ok(data)
    }

    pub fn handle(&mut self, request: &Value) -> Result<Value> {
        let command: Command = serde_json::from_value(request.clone())?;
        if !matches!(command, Command::Confirm { .. }) {
            self.prompt = None;
        }
        if let Some(job) = &self.output {
            return match command {
                Command::Cancel => {
                    job.control.stop();
                    Ok(json!(true))
                }
                Command::Progress => self.poll(),
                _ => bail!("Wait for the current task to finish or cancel first."),
            };
        }
        let background_import = matches!(command, Command::Import { .. });
        match command {
            Command::Import { paths, .. }
                if paths.len() == 1 && document::extension(&paths[0]) == "csv" =>
            {
                self.load_csv(&paths[0])
            }
            Command::Import { paths, append } | Command::Open { paths, append } => {
                let (book, previous) = if append {
                    (self.book.clone(), self.paths.clone())
                } else {
                    (Book::default(), vec![])
                };
                if !background_import {
                    let outcome = load_documents(book, previous, paths, &Control::default())?;
                    return Ok(self.complete(outcome));
                }
                self.begin(move |ctl| load_documents(book, previous, paths, ctl))
            }
            Command::Arrange { index, target } => {
                ensure!(index < self.book.files.len(), "Select a file first.");
                if let Some(to) = target {
                    ensure!(to < self.book.files.len(), "Choose a valid position.");
                    let file = self.book.files.remove(index);
                    let path = self.paths.remove(index);
                    self.book.files.insert(to, file);
                    self.paths.insert(to, path);
                } else {
                    self.book.files.remove(index);
                    self.paths.remove(index);
                }
                Ok(self.files())
            }
            Command::Csv { path } => self.load_csv(&path),
            Command::ForgetCsv => {
                self.csv = None;
                self.plan = None;
                Ok(json!(true))
            }
            Command::Stocks => {
                let library = Library::load(&crate::data_dir()?.join(labels::PRESETS_FILE))?;
                let result = stocks(&library);
                self.presets = Some(library);
                Ok(result)
            }
            Command::NewStock { name, sheet } => self.change_stock(
                Some(Preset {
                    name: name.trim().to_owned(),
                    sheet,
                }),
                None,
            ),
            Command::RemoveStock { index } => self.change_stock(None, Some(index)),
            Command::Preview { settings, guides } => self.preview(settings, guides.unwrap_or(true)),
            Command::Side {
                revision,
                index,
                guides,
            } => render(
                self.reviewed(revision)?.as_ref(),
                revision,
                index,
                guides.unwrap_or(true),
            ),
            Command::Export { revision, path } => {
                let plan = self.reviewed(revision)?;
                ensure!(
                    crate::store::local(&path)
                        && !self
                            .paths
                            .iter()
                            .any(|p| p.as_os_str().eq_ignore_ascii_case(path.as_os_str())),
                    "Choose a new local file separate from your sources."
                );
                self.begin(move |ctl| {
                    output::export(&plan, &path, ctl)?;
                    Ok(Outcome::Published(format!(
                        "Saved {} sides to {}.",
                        plan.sides(),
                        path.display()
                    )))
                })
            }
            Command::Devices { name } => {
                if let Some(selected) = &name {
                    ensure!(
                        self.devices.devices.iter().any(|d| d.name == *selected),
                        "Choose an installed printer."
                    );
                }
                self.devices = printer::snapshot(name)?;
                Ok(spooler(&self.devices))
            }
            Command::Prepare {
                name,
                command,
                job,
                revision,
            } => self.prepare(name, &command, job, revision),
            Command::Confirm { prompt } => self.confirm(prompt),
            Command::Decline => Ok(json!(true)),
            Command::Progress | Command::Cancel => bail!("No task in progress."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbImage;

    fn proof() -> Result<Engine> {
        let mut engine = Engine::default();
        let mut data = Cursor::new(Vec::new());
        RgbImage::from_pixel(36, 64, Rgb([0, 80, 210])).write_to(&mut data, ImageFormat::Png)?;
        engine.book.files.push(document::Source::load(
            "test.png".into(),
            data.into_inner(),
        )?);
        Ok(engine)
    }

    #[test]
    fn booklet_repeated_pages_and_invalid_layout_invalidate_proof() -> Result<()> {
        let mut engine = proof()?;
        let mut request = json!({"op":"preview","settings":{"kind":"documents","booklet":true,
            "paper":"Letter","range":"1,1,1,1,1","margin":5,"right":false,"fold":true,"nup":1,"duplex":0}});
        let result = engine.handle(&request)?;
        let revision = result["info"]["revision"].as_u64().unwrap();
        assert_eq!(result["info"]["sheets"], 2);
        assert!(result["info"]["legend"].as_str().unwrap().contains("blank"));
        let plan = engine.reviewed(revision)?;
        let file = output::pdf(&plan, 72, &Control::default())?;
        assert!(file.starts_with(b"%PDF-"));
        assert!(file.windows(19).any(|word| word == b"DuplexFlipShortEdge"));
        request["settings"]["range"] = json!("2-4");
        assert!(engine.handle(&request).is_err());
        assert!(engine.reviewed(revision).is_err());
        Ok(())
    }

    #[test]
    fn csv_labels_apply_start_cell_and_repetitions() -> Result<()> {
        let mut engine = Engine::default();
        engine.csv.replace(Arc::new(Csv::parse(
            "test.csv".into(),
            b"Item\nAlpha\nBeta",
        )?));
        let result = engine.handle(&json!({"op":"preview","settings":{"kind":"labels","csv":true,
            "text":"{Item}","sheet":STOCKS[0].1,"first":21,"copies":2,"size":11,"center":true,"borders":false}}))?;
        assert_eq!(result["info"]["sides"], 2);
        let Content::Labels(layout) = &engine.plan.as_ref().unwrap().content else {
            unreachable!()
        };
        assert!(layout.at(0, 19).is_none());
        assert_eq!(layout.at(1, 0).unwrap().lines, ["Alpha"]);
        assert_eq!(layout.at(1, 1).unwrap().lines, ["Beta"]);
        let revision = engine.revision;
        let no_guides =
            engine.handle(&json!({"op":"side","revision":revision,"index":0,"guides":false}))?;
        let preview =
            image::load_from_memory(&STANDARD.decode(no_guides["image"].as_str().unwrap())?)?;
        let plain = Renderer::new(engine.reviewed(revision)?.as_ref()).side(0, PREVIEW_DPI)?;
        assert_eq!(preview.to_rgb8(), plain);
        assert_ne!(result["image"], no_guides["image"]);
        Ok(())
    }

    #[test]
    fn invalid_and_cancelled_imports_retain_the_reviewed_layout() -> Result<()> {
        let mut engine = proof()?;
        let result = engine.handle(&json!({"op":"preview","settings":{"kind":"documents",
            "booklet":false,"paper":"A4","range":"1","margin":4,
            "right":false,"fold":false,"nup":2,"duplex":1}}))?;
        let revision = result["info"]["revision"].as_u64().unwrap();
        assert_eq!(
            result["info"]["slots"],
            json!(["test.png · page 1", "Blank"])
        );
        engine.handle(&json!({"op":"import","append":false,"paths":[r"C:\a.pdf",r"C:\b.csv"]}))?;
        assert!(engine.finish().is_err());
        engine.begin(|_| Ok(Outcome::Loaded(Book::default(), vec![])))?;
        engine.handle(&json!({"op":"cancel"}))?;
        assert!(engine.finish().is_err());
        assert_eq!(engine.book.files.len(), 1);
        assert_eq!(engine.reviewed(revision)?.sides(), 1);
        Ok(())
    }

    #[test]
    fn cancelled_or_stale_device_confirmation_never_reaches_windows() -> Result<()> {
        let mut engine = Engine::default();
        engine.devices.devices.push(Device {
            name: "Synthetic".into(),
            port: "Test".into(),
            driver: "Test".into(),
            location: String::new(),
            status: "Unknown".into(),
            paused: false,
            default: false,
            jobs: 0,
        });
        engine.devices.selected = Some("Synthetic".into());
        let prepare = json!({"op":"prepare","name":"Synthetic","command":"pause_queue"});
        let prompt = engine.handle(&prepare)?;
        engine.handle(&json!({"op":"decline"}))?;
        assert!(engine.prompt.is_none());
        let next = engine.handle(&prepare)?;
        assert_ne!(next["prompt"], prompt["prompt"]);
        assert!(engine.confirm(prompt["prompt"].as_u64().unwrap()).is_err());
        assert!(engine.prompt.is_none() && engine.output.is_none());
        Ok(())
    }
}
