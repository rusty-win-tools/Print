use crate::{
    document::{Book, MAX_PAGES},
    labels::{LabelLayout, LabelSpec},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Paper {
    #[default]
    A4,
    Letter,
}

impl Paper {
    pub fn name(self) -> &'static str {
        match self {
            Self::A4 => "A4",
            Self::Letter => "US Letter",
        }
    }
    pub fn mm(self) -> (f32, f32) {
        match self {
            Self::A4 => (210., 297.),
            Self::Letter => (215.9, 279.4),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Duplex {
    #[default]
    Single,
    Long,
    Short,
}

impl Duplex {
    pub fn name(self) -> &'static str {
        match self {
            Self::Single => "One-sided",
            Self::Long => "Duplex • long edge",
            Self::Short => "Duplex • short edge",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stock {
    pub paper: Paper,
    pub landscape: bool,
    pub duplex: Duplex,
}

impl Stock {
    pub fn mm(self) -> (f32, f32) {
        let (w, h) = self.paper.mm();
        if self.landscape { (h, w) } else { (w, h) }
    }

    pub fn description(self) -> String {
        format!(
            "{} {} • {}",
            self.paper.name(),
            if self.landscape {
                "landscape"
            } else {
                "portrait"
            },
            self.duplex.name()
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, PartialEq)]
pub struct PageSpec {
    pub paper: Paper,
    pub range: String,
    pub margin: f32,
    pub right_binding: bool,
    pub fold_mark: bool,
    pub nup: usize,
    pub duplex: Duplex,
}

impl Default for PageSpec {
    fn default() -> Self {
        Self {
            paper: Paper::A4,
            range: String::new(),
            margin: 7.,
            right_binding: false,
            fold_mark: false,
            nup: 1,
            duplex: Duplex::Single,
        }
    }
}

pub fn page_selection(text: &str, count: usize) -> Result<Vec<usize>> {
    ensure!(
        (1..=MAX_PAGES).contains(&count),
        "Open a document with 1–{MAX_PAGES} pages"
    );
    if text.trim().is_empty() {
        return Ok((0..count).collect());
    }
    let value = |s: &str| -> Result<usize> {
        let n: usize = s
            .trim()
            .parse()
            .context("Enter page numbers or ranges, e.g. 1,3-6,9")?;
        ensure!((1..=count).contains(&n), "Page {n} is outside 1–{count}");
        Ok(n - 1)
    };
    let mut pages = Vec::new();
    for piece in text.split(',') {
        if let Some((first, last)) = piece.split_once('-') {
            let (a, b) = (value(first)?, value(last)?);
            if a > b {
                pages.extend((b..=a).rev());
            } else {
                pages.extend(a..=b);
            }
        } else {
            pages.push(value(piece)?);
        }
        ensure!(
            pages.len() <= MAX_PAGES,
            "Selection exceeds {MAX_PAGES} pages"
        );
    }
    Ok(pages)
}

pub fn booklet(pages: &[usize], right_binding: bool) -> Vec<Vec<Option<usize>>> {
    let total = pages.len().next_multiple_of(4);
    let mut result = Vec::with_capacity(total / 2);
    // Work from the outside sheet in. The unfilled tail becomes blank pages.
    for sheet in 0..total / 4 {
        let low = sheet * 2;
        let high = total - 1 - low;
        for pair in [[high, low], [low + 1, high - 1]] {
            let mut cells = pair.map(|p| pages.get(p).copied());
            if right_binding {
                cells.reverse();
            }
            result.push(cells.to_vec());
        }
    }
    result
}

pub struct DocumentLayout {
    pub book: Book,
    pub order: Vec<Vec<Option<usize>>>,
    pub cells: Vec<Area>,
    pub booklet: bool,
    pub fold_mark: bool,
}

pub enum Content {
    Documents(DocumentLayout),
    Labels(LabelLayout),
}

pub struct Plan {
    pub stock: Stock,
    pub content: Content,
}

impl Plan {
    pub fn documents(book: Book, options: &PageSpec, impose: bool) -> Result<Self> {
        let pages = page_selection(&options.range, book.count())?;
        let nup = if impose { 2 } else { options.nup };
        ensure!(matches!(nup, 1 | 2 | 4), "Choose 1, 2 or 4 pages per side");
        let stock = Stock {
            paper: options.paper,
            landscape: nup == 2,
            duplex: if impose {
                Duplex::Short
            } else {
                options.duplex
            },
        };
        let order = if impose {
            booklet(&pages, options.right_binding)
        } else {
            pages
                .chunks(nup)
                .map(|chunk| (0..nup).map(|i| chunk.get(i).copied()).collect())
                .collect()
        };
        let (w, h) = stock.mm();
        let cols = if nup == 1 { 1 } else { 2 };
        let slot_w = w / cols as f32;
        let slot_h = h / (nup / cols) as f32;
        let m = options.margin;
        ensure!(
            (0.0..=35.0).contains(&m),
            "Margin must be between 0 and 35 mm"
        );
        let cells = (0..nup)
            .map(|i| Area {
                x: (i % cols) as f32 * slot_w + m,
                y: (i / cols) as f32 * slot_h + m,
                w: slot_w - 2. * m,
                h: slot_h - 2. * m,
            })
            .collect();
        Ok(Self {
            stock,
            content: Content::Documents(DocumentLayout {
                book,
                order,
                cells,
                booklet: impose,
                fold_mark: impose && options.fold_mark,
            }),
        })
    }

    pub fn labels(options: &LabelSpec) -> Result<Self> {
        let stock = Stock {
            paper: options.sheet.paper,
            landscape: false,
            duplex: Duplex::Single,
        };
        Ok(Self {
            stock,
            content: Content::Labels(LabelLayout::new(options)?),
        })
    }

    pub fn title(&self) -> &'static str {
        match &self.content {
            Content::Documents(d) if d.booklet => "Booklet",
            Content::Documents(_) => "Pages",
            Content::Labels(_) => "Labels",
        }
    }

    pub fn sides(&self) -> usize {
        match &self.content {
            Content::Documents(doc) => doc.order.len(),
            Content::Labels(labels) => labels.sides(),
        }
    }

    pub fn sheets(&self) -> usize {
        if self.stock.duplex == Duplex::Single {
            self.sides()
        } else {
            self.sides().div_ceil(2)
        }
    }

    pub fn legend(&self, side: usize) -> String {
        let name = if self.stock.duplex == Duplex::Single {
            format!("Sheet {}", side + 1)
        } else {
            format!(
                "Sheet {} • {}",
                side / 2 + 1,
                if side.is_multiple_of(2) {
                    "front"
                } else {
                    "back"
                }
            )
        };
        match &self.content {
            Content::Documents(doc) => {
                let numbers = doc.order[side]
                    .iter()
                    .map(|p| p.map_or_else(|| "blank".into(), |i| format!("p. {}", i + 1)))
                    .collect::<Vec<_>>();
                format!("{name}   /   {}", numbers.join("  ·  "))
            }
            Content::Labels(labels) => format!(
                "{name}   /   {} labels total{}",
                labels.count(),
                if labels.reduced {
                    " • text fitted"
                } else {
                    ""
                }
            ),
        }
    }
}
