use crate::{
    document,
    layout::{Area, Paper},
};
use ab_glyph::{Font, FontArc, ScaleFont};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

pub const PADDING: f32 = 2.;
pub const MAX_LABELS: usize = 2_000;
pub const PRESETS_FILE: &str = "label-sheets.json";

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sheet {
    pub paper: Paper,
    pub columns: usize,
    pub rows: usize,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub pitch_x: f32,
    pub pitch_y: f32,
}

pub const STOCKS: [(&str, Sheet); 4] = [
    (
        "A4 • 21 address labels",
        Sheet {
            paper: Paper::A4,
            columns: 3,
            rows: 7,
            left: 7.25,
            top: 15.15,
            width: 63.5,
            height: 38.1,
            pitch_x: 66.,
            pitch_y: 38.1,
        },
    ),
    (
        "Letter • 30 address labels",
        Sheet {
            paper: Paper::Letter,
            columns: 3,
            rows: 10,
            left: 4.7625,
            top: 12.7,
            width: 66.675,
            height: 25.4,
            pitch_x: 69.85,
            pitch_y: 25.4,
        },
    ),
    (
        "Letter • 10 cards",
        Sheet {
            paper: Paper::Letter,
            columns: 2,
            rows: 5,
            left: 12.7,
            top: 12.7,
            width: 88.9,
            height: 50.8,
            pitch_x: 88.9,
            pitch_y: 50.8,
        },
    ),
    (
        "A4 • 8 shipping labels",
        Sheet {
            paper: Paper::A4,
            columns: 2,
            rows: 4,
            left: 5.,
            top: 8.5,
            width: 100.,
            height: 70.,
            pitch_x: 100.,
            pitch_y: 70.,
        },
    ),
];

impl Sheet {
    pub fn validate(self) -> Result<()> {
        let (w, h) = self.paper.mm();
        ensure!(
            (1..=12).contains(&self.columns) && (1..=30).contains(&self.rows),
            "Choose 1–12 columns and 1–30 rows"
        );
        ensure!(
            (10.0..=w).contains(&self.width) && (8.0..=h).contains(&self.height),
            "Labels must be at least 10 × 8 mm and fit the paper"
        );
        ensure!(
            (self.width..=w).contains(&self.pitch_x) && (self.height..=h).contains(&self.pitch_y),
            "Pitch is the distance between label origins. Set it at least as large as each label."
        );
        let last = self.area(self.capacity() - 1);
        ensure!(
            self.left >= 0.
                && self.top >= 0.
                && last.x + last.w <= w + 0.001
                && last.y + last.h <= h + 0.001,
            "Last label falls outside {}. Check margins, pitch, row and column counts.",
            self.paper.name()
        );
        Ok(())
    }

    pub fn capacity(self) -> usize {
        self.columns * self.rows
    }

    pub fn area(self, index: usize) -> Area {
        Area {
            x: self.left + self.pitch_x * (index % self.columns) as f32,
            y: self.top + self.pitch_y * (index / self.columns) as f32,
            w: self.width,
            h: self.height,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    pub name: String,
    pub sheet: Sheet,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Library {
    pub presets: Vec<Preset>,
}

impl Library {
    fn check(&self) -> Result<()> {
        ensure!(self.presets.len() <= 32, "Save up to 32 custom sheets");
        let mut names = HashSet::new();
        for p in &self.presets {
            ensure!(
                !p.name.trim().is_empty()
                    && p.name.chars().count() <= 60
                    && !p.name.chars().any(char::is_control),
                "Give the sheet a name of 1–60 characters"
            );
            ensure!(
                names.insert(p.name.trim().to_lowercase()),
                "This sheet name is already in use"
            );
            p.sheet.validate()?;
        }
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Self> {
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        let lib: Self = serde_json::from_slice(&document::read(path, 64 * 1024)?)?;
        lib.check()?;
        Ok(lib)
    }

    pub fn save(&self, path: &Path, previous: &Self) -> Result<()> {
        self.check()?;
        ensure!(
            Self::load(path)? == *previous,
            "Sheet presets changed on disk. Restart to reload them."
        );
        let mut pending =
            tempfile::NamedTempFile::new_in(path.parent().context("Preset folder unavailable")?)?;
        pending.write_all(&serde_json::to_vec(self)?)?;
        pending.as_file().sync_all()?;
        pending.persist(path).map_err(|e| e.error)?;
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Csv {
    pub name: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

impl Csv {
    pub fn parse(name: String, bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= 2 << 20, "CSV exceeds 2 MiB");
        let mut reader = csv::ReaderBuilder::new().from_reader(bytes);
        let headers: Vec<_> = reader
            .headers()?
            .iter()
            .map(|h| h.trim().to_owned())
            .collect();
        ensure!(
            (1..=64).contains(&headers.len()),
            "Use a UTF-8 CSV header with 1–64 columns"
        );
        let mut unique = HashSet::new();
        for field in &headers {
            ensure!(
                !field.is_empty()
                    && field.len() <= 96
                    && !field.contains(['{', '}'])
                    && !field.chars().any(char::is_control)
                    && unique.insert(field),
                "Use unique column names (1–96 bytes, no braces)"
            );
        }
        let mut rows = Vec::new();
        for record in reader.records() {
            let row = record.context("CSV rows must be UTF-8 and match the header width")?;
            ensure!(rows.len() < MAX_LABELS, "CSV exceeds {MAX_LABELS} records");
            rows.push(row.iter().map(str::to_owned).collect());
        }
        ensure!(!rows.is_empty(), "CSV has no data rows");
        Ok(Self {
            name,
            headers,
            rows,
        })
    }

    pub fn expand(&self, template: &str) -> Result<Vec<String>> {
        enum Part {
            Literal(String),
            Field(usize),
        }
        let mut chars = template.chars().peekable();
        let mut parts = Vec::new();
        let mut literal = String::new();
        while let Some(c) = chars.next() {
            match c {
                '{' | '}' if chars.peek() == Some(&c) => {
                    chars.next();
                    literal.push(c);
                }
                '{' => {
                    if !literal.is_empty() {
                        parts.push(Part::Literal(std::mem::take(&mut literal)));
                    }
                    let mut key = String::new();
                    loop {
                        let c = chars.next().context("Unclosed {column} field")?;
                        if c == '}' {
                            break;
                        }
                        key.push(c);
                    }
                    let i = self
                        .headers
                        .iter()
                        .position(|h| h == key.trim())
                        .with_context(|| format!("Unknown CSV field: {{{key}}}"))?;
                    parts.push(Part::Field(i));
                }
                '}' => bail!("Unexpected }}. Double braces to print them literally."),
                c => literal.push(c),
            }
        }
        parts.push(Part::Literal(literal));
        let mut output = Vec::with_capacity(self.rows.len());
        let mut bytes = 0usize;
        for (i, row) in self.rows.iter().enumerate() {
            let mut text = String::new();
            for part in &parts {
                let value = match part {
                    Part::Literal(s) => s,
                    Part::Field(index) => &row[*index],
                };
                ensure!(
                    text.len() + value.len() <= 4096,
                    "CSV record {} produces more than 4 KiB of text",
                    i + 1
                );
                text.push_str(value);
            }
            bytes += text.len();
            ensure!(bytes <= 1024 * 1024, "Expanded CSV text exceeds 1 MiB");
            output.push(text);
        }
        Ok(output)
    }
}

#[derive(Clone, PartialEq)]
pub struct LabelSpec {
    pub sheet: Sheet,
    pub manual: String,
    pub csv: Option<Arc<Csv>>,
    pub use_csv: bool,
    pub template: String,
    pub first: usize,
    pub copies: usize,
    pub font_pt: f32,
    pub center: bool,
    pub borders: bool,
}

impl Default for LabelSpec {
    fn default() -> Self {
        Self {
            sheet: STOCKS[0].1,
            manual: String::new(),
            csv: None,
            use_csv: false,
            template: String::new(),
            first: 1,
            copies: 1,
            font_pt: 12.,
            center: false,
            borders: false,
        }
    }
}

impl LabelSpec {
    fn records(&self) -> Result<Vec<String>> {
        if self.use_csv {
            return self
                .csv
                .as_ref()
                .context("Open a CSV with column headers")?
                .expand(&self.template);
        }
        let mut records = Vec::new();
        let mut block = Vec::new();
        for line in self.manual.lines().chain(std::iter::once("")) {
            if line.trim().is_empty() {
                if !block.is_empty() {
                    records.push(block.join("\n"));
                    block.clear();
                }
            } else {
                block.push(line.trim());
            }
        }
        ensure!(!records.is_empty(), "Enter label text or open a CSV");
        Ok(records)
    }
}

pub fn font() -> &'static FontArc {
    static FONT: OnceLock<FontArc> = OnceLock::new();
    FONT.get_or_init(|| {
        let dir = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()));
        std::fs::read(dir.join("Fonts").join("segoeui.ttf"))
            .ok()
            .and_then(|bytes| FontArc::try_from_vec(bytes).ok())
            .unwrap_or_else(|| FontArc::try_from_slice(epaint_default_fonts::UBUNTU_LIGHT).unwrap())
    })
}

pub fn scale(em: f32) -> f32 {
    em * font().height_unscaled() / font().units_per_em().unwrap_or(1000.)
}

pub fn measure(line: &str, size: f32) -> f32 {
    let f = font().as_scaled(scale(size));
    let mut width = 0.;
    let mut previous = None;
    for c in line.chars() {
        let glyph = f.glyph_id(c);
        if let Some(prev) = previous {
            width += f.kern(prev, glyph);
        }
        width += f.h_advance(glyph);
        previous = Some(glyph);
    }
    width
}

pub struct Fitted {
    pub lines: Vec<String>,
    pub size: f32,
}

fn fit(text: &str, sheet: Sheet, requested: f32) -> Result<Fitted> {
    ensure!(!text.trim().is_empty(), "Record is blank");
    ensure!(text.len() <= 4096, "Label exceeds 4 KiB");
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        ensure!(
            !c.is_control() && font().glyph_id(c).0 != 0,
            "The label font cannot display U+{:04X}",
            c as u32
        );
    }
    let w = (sheet.width - 2. * PADDING) * 72. / 25.4;
    let h = (sheet.height - 2. * PADDING) * 72. / 25.4;
    let mut size = requested;
    loop {
        let mut lines = Vec::new();
        let mut fits = true;
        let space = measure(" ", size);
        for paragraph in text.lines() {
            let mut line = String::new();
            let mut used = 0.;
            for word in paragraph.split_whitespace() {
                let width = measure(word, size);
                if width > w {
                    fits = false;
                    break;
                }
                if !line.is_empty() && used + space + width > w {
                    lines.push(std::mem::take(&mut line));
                    used = 0.;
                }
                if !line.is_empty() {
                    used += space;
                    line.push(' ');
                }
                used += width;
                line.push_str(word);
            }
            lines.push(line);
            if !fits || scale(size) * lines.len() as f32 > h {
                fits = false;
                break;
            }
        }
        if fits {
            return Ok(Fitted { lines, size });
        }
        ensure!(
            size > 6.,
            "Text will not fit at 6 pt. Shorten long words or enlarge the label."
        );
        size = (size - 0.5).max(6.);
    }
}

pub struct LabelLayout {
    pub sheet: Sheet,
    pub center: bool,
    pub borders: bool,
    pub reduced: bool,
    records: Vec<Fitted>,
    copies: usize,
    skip: usize,
}

impl LabelLayout {
    pub fn new(options: &LabelSpec) -> Result<Self> {
        options.sheet.validate()?;
        ensure!(
            (6.0..=48.0).contains(&options.font_pt),
            "Choose 6–48 pt type"
        );
        let cap = options.sheet.capacity();
        ensure!(
            (1..=cap).contains(&options.first),
            "Start position must be 1–{cap}"
        );
        let input = options.records()?;
        ensure!(
            (1..=MAX_LABELS).contains(&options.copies)
                && input.len() * options.copies <= MAX_LABELS,
            "Use at most {MAX_LABELS} labels including repeats"
        );
        ensure!(
            (input.len() * options.copies + options.first - 1).div_ceil(cap) <= 256,
            "Use up to 256 sheets"
        );
        let mut records = Vec::new();
        let mut reduced = false;
        for (i, text) in input.iter().enumerate() {
            let record = fit(text, options.sheet, options.font_pt)
                .with_context(|| format!("Label record {}", i + 1))?;
            reduced |= record.size < options.font_pt;
            records.push(record);
        }
        Ok(Self {
            sheet: options.sheet,
            center: options.center,
            borders: options.borders,
            reduced,
            records,
            copies: options.copies,
            skip: options.first - 1,
        })
    }

    pub fn count(&self) -> usize {
        self.records.len() * self.copies
    }
    pub fn sides(&self) -> usize {
        (self.skip + self.count()).div_ceil(self.sheet.capacity())
    }
    pub fn at(&self, side: usize, cell: usize) -> Option<&Fitted> {
        let index = (side * self.sheet.capacity() + cell).checked_sub(self.skip)?;
        self.records.get(index / self.copies)
    }
}
