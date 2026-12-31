use crate::{
    document::{Book, Reader, Source},
    labels::{Csv, LabelLayout, LabelSpec, Library, Preset, STOCKS},
    layout::{self, Content, Duplex, PageSpec, Paper, Plan},
    output,
    render::Renderer,
    worker::Control,
};
use image::{ImageEncoder, Rgb, RgbImage, codecs::png::PngEncoder};
use std::{io::Write, sync::Arc};

fn ctl() -> Control {
    Control::new(&pulse_ui::egui::Context::default())
}

fn png(color: [u8; 3]) -> Vec<u8> {
    let image = RgbImage::from_pixel(70, 100, Rgb(color));
    let mut data = Vec::new();
    PngEncoder::new(&mut data)
        .write_image(image.as_raw(), 70, 100, image::ExtendedColorType::Rgb8)
        .unwrap();
    data
}

fn colors() -> Book {
    let files = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0]]
        .into_iter()
        .enumerate()
        .map(|(i, c)| Source::load(format!("{i}.PNG"), png(c)).unwrap())
        .collect();
    Book { files }
}

#[test]
fn range_preserves_intended_order_and_bounds() {
    assert_eq!(
        layout::page_selection(" 5,1, 4-2, 1 ", 5).unwrap(),
        [4, 0, 3, 2, 1, 0]
    );
    assert_eq!(layout::page_selection("", 3).unwrap(), [0, 1, 2]);
    for range in ["0", "1-6", "1,,3", "1-", "0-1", "9", "a", "1-2-3"] {
        assert!(layout::page_selection(range, 5).is_err(), "{range}");
    }
    assert!(layout::page_selection("1-256,1", 256).is_err());
}

#[test]
fn booklet_has_foldable_front_back_pairs_blanks_and_mirrored_binding() {
    let eight: Vec<_> = (1..=8).collect();
    let order = layout::booklet(&eight, false);
    assert_eq!(
        order,
        [
            [Some(8), Some(1)],
            [Some(2), Some(7)],
            [Some(6), Some(3)],
            [Some(4), Some(5)]
        ]
    );
    assert_eq!(
        layout::booklet(&eight[..5], false),
        [
            [None, Some(1)],
            [Some(2), None],
            [None, Some(3)],
            [Some(4), Some(5)]
        ]
    );
    assert_eq!(
        layout::booklet(&eight[..4], true),
        [[Some(1), Some(4)], [Some(3), Some(2)]]
    );
    for length in 1..=256usize {
        let pages = (0..length).collect::<Vec<_>>();
        let imposed = layout::booklet(&pages, false);
        assert_eq!(imposed.len(), length.div_ceil(4) * 2);
        let mut restored = imposed.into_iter().flatten().flatten().collect::<Vec<_>>();
        restored.sort_unstable();
        assert_eq!(restored, pages);
    }
}

#[test]
fn imposed_pdf_opens_with_windows_and_keeps_each_side_in_order() {
    let layout = Plan::documents(colors(), &PageSpec::default(), true).unwrap();
    assert_eq!(layout.stock.duplex, Duplex::Short);
    assert_eq!(layout.sheets(), 1);
    assert_eq!(layout.stock.mm(), (297., 210.));
    let bytes = output::pdf(&layout, 72, &ctl()).unwrap();
    assert!(
        bytes
            .windows(b"DuplexFlipShortEdge".len())
            .any(|part| part == b"DuplexFlipShortEdge")
    );
    let pdf = Source::load("imposed.pdf".into(), bytes).unwrap();
    let book = Book { files: vec![pdf] };
    assert_eq!(book.count(), 2);
    let mut reader = Reader::default();
    let mut renderer = Renderer::new(&layout);
    for (side, expected) in [[[255u8, 255, 0], [255, 0, 0]], [[0, 255, 0], [0, 0, 255]]]
        .into_iter()
        .enumerate()
    {
        let preview = renderer.side(side, 72).unwrap();
        let reopened = reader.page(&book, side, (840, 595)).unwrap();
        for image in [preview, reopened] {
            assert!(image.width() > image.height());
            for (i, color) in expected.into_iter().enumerate() {
                let pixel = image
                    .get_pixel(image.width() * (1 + 2 * i as u32) / 4, image.height() / 2)
                    .0;
                assert!(
                    pixel.iter().zip(color).all(|(&v, w)| v.abs_diff(w) < 12),
                    "side {side}, slot {i}: {pixel:?}"
                );
            }
        }
    }
}

#[test]
fn four_up_partial_page_has_margins_and_white_unused_cells() {
    let options = PageSpec {
        range: "3,1,2".into(),
        paper: Paper::Letter,
        nup: 4,
        duplex: Duplex::Long,
        ..Default::default()
    };
    let plan = Plan::documents(colors(), &options, false).unwrap();
    let Content::Documents(doc) = &plan.content else {
        panic!("document expected")
    };
    assert_eq!(doc.order[0], [Some(2), Some(0), Some(1), None]);
    let page = Renderer::new(&plan).side(0, 72).unwrap();
    assert_eq!(page.dimensions(), (612, 792));
    assert_eq!(page.get_pixel(153, 198).0, [0, 0, 255]);
    assert_eq!(page.get_pixel(459, 198).0, [255, 0, 0]);
    assert_eq!(page.get_pixel(153, 594).0, [0, 255, 0]);
    assert_eq!(page.get_pixel(459, 594).0, [255; 3]);
    assert_eq!(page.get_pixel(0, 0).0, [255; 3]);
}

#[test]
fn imports_use_snapshots_reject_bad_files_and_flatten_alpha() {
    let mut source = tempfile::Builder::new()
        .suffix(".png")
        .tempfile_in(".")
        .unwrap();
    let mut data = Vec::new();
    PngEncoder::new(&mut data)
        .write_image(
            &[255, 0, 0, 0, 255, 0, 0, 128],
            2,
            1,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
    source.write_all(&data).unwrap();
    let book = Book::default()
        .append(vec![source.path().to_owned()], &ctl())
        .unwrap();
    drop(source);
    let image = Reader::default().page(&book, 0, (500, 500)).unwrap();
    assert_eq!(image.get_pixel(0, 0).0, [255; 3]);
    assert_eq!(image.get_pixel(1, 0).0, [255, 127, 127]);
    assert!(book.locate(1).is_err());
    assert!(Source::load("image.bmp".into(), b"bad data".to_vec()).is_err());
    assert!(Source::load("image.txt".into(), data).is_err());
}

#[test]
fn csv_merge_handles_quotes_newlines_and_literal_braces_without_recursion() {
    let csv = Csv::parse(
        "sample.csv".into(),
        b"Name,Info\r\n\"Lopez, Ana\",\"North\nGate\"\r\n{Info},West\r\n",
    )
    .unwrap();
    assert_eq!(
        csv.expand("{{ID}} {Name}\n{Info}").unwrap(),
        ["{ID} Lopez, Ana\nNorth\nGate", "{ID} {Info}\nWest"]
    );
    assert!(csv.expand("{Missing}").is_err());
    assert!(csv.expand("{Name").is_err());
    assert!(Csv::parse("x.csv".into(), b"A,A\nx,y").is_err());
    assert!(Csv::parse("x.csv".into(), b"A,B\nx").is_err());
    let spec = LabelSpec {
        csv: Some(Arc::new(csv)),
        use_csv: true,
        template: "{Name}\n{Info}".into(),
        ..Default::default()
    };
    let labels = LabelLayout::new(&spec).unwrap();
    assert_eq!(
        labels.at(0, 0).unwrap().lines,
        ["Lopez, Ana", "North", "Gate"]
    );
}

#[test]
fn label_sheet_skips_used_cells_then_repeats_across_sheets() {
    let spec = LabelSpec {
        manual: "Alpha\nOne\r\n\r\nBeta\nTwo".into(),
        copies: 2,
        first: 20,
        ..Default::default()
    };
    let plan = Plan::labels(&spec).unwrap();
    let Content::Labels(labels) = &plan.content else {
        panic!("labels expected")
    };
    assert_eq!(labels.sides(), 2);
    assert!(labels.at(0, 18).is_none());
    assert_eq!(labels.at(0, 19).unwrap().lines, ["Alpha", "One"]);
    assert_eq!(labels.at(0, 20).unwrap().lines, ["Alpha", "One"]);
    assert_eq!(labels.at(1, 0).unwrap().lines, ["Beta", "Two"]);
    assert!(labels.at(1, 2).is_none());
    let page = Renderer::new(&plan).side(0, 72).unwrap();
    let ink: Vec<_> = page
        .enumerate_pixels()
        .filter(|(_, _, p)| p[0] < 100)
        .collect();
    assert!(!ink.is_empty());
    assert!(ink.iter().all(|(x, y, _)| *x >= 207 && *y >= 690));
    let bytes = output::pdf(&plan, 72, &ctl()).unwrap();
    assert!(bytes.windows(11).any(|s| s == b"FlateDecode"));
    assert_eq!(Source::load("labels.pdf".into(), bytes).unwrap().count, 2);
}

#[test]
fn label_stock_validation_and_fit_prevent_overflow() {
    for (_, sheet) in STOCKS {
        sheet.validate().unwrap();
    }
    let mut spec = LabelSpec {
        manual: "Large type\nsecond line\nthird line\nlast line".into(),
        font_pt: 46.,
        ..Default::default()
    };
    let fitted = LabelLayout::new(&spec).unwrap();
    assert!(fitted.reduced);
    spec.manual = "x".repeat(1000);
    assert!(LabelLayout::new(&spec).is_err());
    spec.sheet.pitch_x = 5.;
    assert!(spec.sheet.validate().is_err());
    spec.sheet = STOCKS[1].1;
    spec.sheet.top += 20.;
    assert!(spec.sheet.validate().is_err());
}

#[test]
fn reusable_presets_do_not_override_external_changes() {
    let mut path = tempfile::NamedTempFile::new_in(".").unwrap();
    let original = Library::default();
    path.write_all(&serde_json::to_vec(&original).unwrap())
        .unwrap();
    let path = path.into_temp_path();
    let lib = Library {
        presets: vec![Preset {
            name: "Cards".into(),
            sheet: STOCKS[2].1,
        }],
    };
    lib.save(&path, &original).unwrap();
    assert_eq!(Library::load(&path).unwrap(), lib);
    assert!(original.save(&path, &original).is_err());
    assert_eq!(Library::load(&path).unwrap(), lib);
}
