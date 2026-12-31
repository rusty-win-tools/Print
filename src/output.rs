use crate::{
    document,
    layout::{Content as Body, Duplex, Plan},
    render::{OUTPUT_DPI, Renderer},
    worker::Control,
};
use anyhow::{Context, Result, ensure};
use flate2::{Compression, write::ZlibEncoder};
use image::codecs::jpeg::JpegEncoder;
use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref};
use std::{io::Write, path::Path};

pub fn pdf(plan: &Plan, dpi: u32, ctl: &Control) -> Result<Vec<u8>> {
    let count = plan.sides();
    ensure!((1..=256).contains(&count), "Use 1–256 sides per PDF");
    let mut file = Pdf::new();
    file.set_version(1, 7);
    let root = Ref::new(1);
    let tree = Ref::new(2);
    let sides: Vec<_> = (0..count).map(|i| Ref::new(3 + i as i32 * 3)).collect();
    let duplex = match plan.stock.duplex {
        Duplex::Single => Name(b"Simplex"),
        Duplex::Short => Name(b"DuplexFlipShortEdge"),
        Duplex::Long => Name(b"DuplexFlipLongEdge"),
    };
    file.catalog(root)
        .pages(tree)
        .viewer_preferences()
        .pair(Name(b"PrintScaling"), Name(b"None"))
        .pair(Name(b"Duplex"), duplex);
    file.pages(tree)
        .kids(sides.iter().copied())
        .count(count as i32);
    let (w, h) = plan.stock.mm();
    let (w, h) = (w * 72. / 25.4, h * 72. / 25.4);
    let mut renderer = Renderer::new(plan);
    let mut encoded = 0;
    for (i, &reference) in sides.iter().enumerate() {
        ctl.check()?;
        ctl.update(format!("Creating PDF • side {} of {count}", i + 1));
        let bitmap = renderer
            .side(i, dpi)
            .with_context(|| format!("Rendering side {}", i + 1))?;
        let (data, filter) = if matches!(plan.content, Body::Labels(_)) {
            let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
            z.write_all(bitmap.as_raw())?;
            (z.finish()?, Filter::FlateDecode)
        } else {
            let mut jpeg = Vec::new();
            JpegEncoder::new_with_quality(&mut jpeg, 94).encode_image(&bitmap)?;
            (jpeg, Filter::DctDecode)
        };
        encoded += data.len();
        ensure!(
            encoded <= 192 << 20,
            "PDF exceeds 192 MiB. Try a shorter range."
        );
        let image = Ref::new(4 + i as i32 * 3);
        let commands = Ref::new(5 + i as i32 * 3);
        let name = Name(b"Sheet");
        let mut page = file.page(reference);
        page.parent(tree);
        page.media_box(Rect::new(0., 0., w, h));
        page.contents(commands);
        page.resources().x_objects().pair(name, image);
        page.finish();
        let mut xobject = file.image_xobject(image, &data);
        xobject.width(bitmap.width() as i32);
        xobject.height(bitmap.height() as i32);
        xobject.filter(filter);
        xobject.color_space().device_rgb();
        xobject.bits_per_component(8);
        xobject.finish();
        let mut content = Content::new();
        content.save_state();
        content.transform([w, 0., 0., h, 0., 0.]);
        content.x_object(name);
        content.restore_state();
        file.stream(commands, &content.finish());
    }
    ctl.check()?;
    Ok(file.finish())
}

pub fn export(plan: &Plan, path: &Path, ctl: &Control) -> Result<()> {
    ensure!(document::extension(path) == "pdf", "Choose a .pdf filename");
    ensure!(
        !path.try_exists()?,
        "File already exists. Choose a new output name."
    );
    let bytes = pdf(plan, OUTPUT_DPI, ctl)?;
    ctl.check()?;
    let mut pending =
        tempfile::NamedTempFile::new_in(path.parent().context("Choose an output folder")?)?;
    pending.write_all(&bytes)?;
    pending.as_file().sync_all()?;
    ctl.check()?;
    pending.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}
