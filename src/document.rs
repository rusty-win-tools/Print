use crate::worker::Control;
use anyhow::{Context, Result, bail, ensure};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, Rgb, RgbImage};
use std::{
    fs::File,
    io::{Cursor, Read},
    marker::PhantomData,
    path::{Path, PathBuf},
    sync::Arc,
};
use windows::{
    Data::Pdf::{PdfDocument, PdfPageRenderOptions},
    Storage::Streams::{
        Buffer, DataReader, DataWriter, InMemoryRandomAccessStream, InputStreamOptions,
    },
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};

pub const DOCUMENTS: &[&str] = &["pdf", "png", "jpg", "jpeg", "bmp", "webp", "tif", "tiff"];
pub const MAX_PAGES: usize = 256;
const MAX_INPUT: usize = 128 * 1024 * 1024;

pub fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub fn filename(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

pub fn read(path: &Path, max: usize) -> Result<Vec<u8>> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "Expected a regular file");
    ensure!(
        metadata.len() <= max as u64,
        "Exceeds remaining input limit ({} bytes)",
        max
    );
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take((max + 1) as u64).read_to_end(&mut bytes)?;
    ensure!(
        !bytes.is_empty() && bytes.len() <= max,
        "Empty or oversized file"
    );
    Ok(bytes)
}

struct Apartment(PhantomData<*const ()>);

impl Apartment {
    fn open() -> Result<Self> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        Ok(Self(PhantomData))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

struct Pdf {
    document: PdfDocument,
    _stream: InMemoryRandomAccessStream,
    _apartment: Apartment,
}

impl Pdf {
    fn open(bytes: &[u8]) -> Result<Self> {
        let apartment = Apartment::open()?;
        let stream = InMemoryRandomAccessStream::new()?;
        let writer = DataWriter::CreateDataWriter(&stream.GetOutputStreamAt(0)?)?;
        writer.WriteBytes(bytes)?;
        ensure!(
            writer.StoreAsync()?.join()? as usize == bytes.len(),
            "Could not buffer the full PDF"
        );
        writer.DetachStream()?;
        stream.Seek(0)?;
        let document = PdfDocument::LoadFromStreamAsync(&stream)?
            .join()
            .context("Windows cannot open this PDF. Use an unprotected, valid PDF.")?;
        Ok(Self {
            document,
            _stream: stream,
            _apartment: apartment,
        })
    }

    fn page(&self, index: usize, target: (u32, u32)) -> Result<RgbImage> {
        let page = self.document.GetPage(index.try_into()?)?;
        let size = page.Size()?;
        ensure!(
            size.Width > 0. && (0.05..=20.).contains(&(size.Width / size.Height)),
            "Unsupported PDF page dimensions"
        );
        let zoom = (target.0 as f32 / size.Width).min(target.1 as f32 / size.Height);
        let options = PdfPageRenderOptions::new()?;
        options.SetIsIgnoringHighContrast(true)?;
        options.SetDestinationWidth((size.Width * zoom).round().max(1.) as u32)?;
        options.SetDestinationHeight((size.Height * zoom).round().max(1.) as u32)?;
        let rendered = InMemoryRandomAccessStream::new()?;
        let result = page
            .RenderWithOptionsToStreamAsync(&rendered, &options)?
            .join();
        page.Close()?;
        result?;
        let len = u32::try_from(rendered.Size()?)?;
        ensure!(
            (1..=64 << 20).contains(&len),
            "Rendered PDF page exceeds 64 MiB"
        );
        let data = rendered
            .GetInputStreamAt(0)?
            .ReadAsync(&Buffer::Create(len)?, len, InputStreamOptions::None)?
            .join()?;
        let mut bytes = vec![0; len as usize];
        DataReader::FromBuffer(&data)?.ReadBytes(&mut bytes)?;
        image_data(&bytes)
    }
}

fn image_data(bytes: &[u8]) -> Result<RgbImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    ensure!(
        matches!(
            reader.format(),
            Some(
                ImageFormat::Bmp
                    | ImageFormat::Jpeg
                    | ImageFormat::Png
                    | ImageFormat::Tiff
                    | ImageFormat::WebP
            )
        ),
        "Unsupported image (use PNG, JPEG, BMP, TIFF or WebP)"
    );
    let mut limits = Limits::default();
    limits.max_image_width = Some(24_000);
    limits.max_image_height = Some(24_000);
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    ensure!(
        w > 0
            && h > 0
            && u64::from(w) * u64::from(h) <= 40_000_000
            && decoder.total_bytes() <= 256 << 20,
        "Image exceeds 40 megapixels or 256 MiB decoded"
    );
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    if !image.color().has_alpha() {
        return Ok(image.into_rgb8());
    }
    let rgba = image.into_rgba8();
    Ok(RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        Rgb([r, g, b].map(|v| (255 - ((255 - u16::from(v)) * u16::from(a) + 127) / 255) as u8))
    }))
}

#[derive(Clone)]
pub struct Source {
    pub name: String,
    pub count: usize,
    bytes: Arc<Vec<u8>>,
    pdf: bool,
}

impl Source {
    pub fn load(name: String, bytes: Vec<u8>) -> Result<Self> {
        let ext = extension(Path::new(&name));
        ensure!(
            DOCUMENTS.contains(&ext.as_str()),
            "Use PDF, PNG, JPEG, BMP, TIFF or WebP"
        );
        let pdf = ext == "pdf";
        let count = if pdf {
            Pdf::open(&bytes)?.document.PageCount()? as usize
        } else {
            image_data(&bytes)?;
            1
        };
        ensure!(
            (1..=MAX_PAGES).contains(&count),
            "Document must have 1–{MAX_PAGES} pages"
        );
        Ok(Self {
            name,
            count,
            bytes: Arc::new(bytes),
            pdf,
        })
    }
}

#[derive(Clone, Default)]
pub struct Book {
    pub files: Vec<Source>,
}

impl Book {
    pub fn count(&self) -> usize {
        self.files.iter().map(|f| f.count).sum()
    }

    pub fn append(mut self, paths: Vec<PathBuf>, ctl: &Control) -> Result<Self> {
        ensure!(
            !paths.is_empty() && self.files.len() + paths.len() <= 64,
            "Use up to 64 documents"
        );
        let mut left = MAX_INPUT - self.files.iter().map(|f| f.bytes.len()).sum::<usize>();
        for path in paths {
            ctl.check()?;
            let name = filename(&path);
            ctl.update(format!("Opening {name}"));
            let bytes = read(&path, left)
                .with_context(|| format!("Could not read {name} (128 MiB combined limit)"))?;
            left -= bytes.len();
            let file = Source::load(name.clone(), bytes)
                .with_context(|| format!("Could not open {name}"))?;
            ensure!(
                self.count() + file.count <= MAX_PAGES,
                "Combined document exceeds {MAX_PAGES} pages"
            );
            self.files.push(file);
        }
        ctl.check()?;
        Ok(self)
    }

    pub fn locate(&self, mut index: usize) -> Result<(usize, usize)> {
        for (i, file) in self.files.iter().enumerate() {
            if index < file.count {
                return Ok((i, index));
            }
            index -= file.count;
        }
        bail!("Page is outside the loaded document")
    }
}

// Only the current PDF is open in WinRT. Every preview and print uses the same input bytes.
#[derive(Default)]
pub struct Reader {
    pdf: Option<(usize, Pdf)>,
}

impl Reader {
    pub fn page(&mut self, book: &Book, number: usize, target: (u32, u32)) -> Result<RgbImage> {
        let (index, local) = book.locate(number)?;
        let source = &book.files[index];
        let data = if source.pdf {
            if self.pdf.as_ref().is_none_or(|(key, _)| *key != index) {
                self.pdf = None;
                self.pdf = Some((index, Pdf::open(&source.bytes)?));
            }
            self.pdf.as_ref().unwrap().1.page(local, target)
        } else {
            image_data(&source.bytes)
        };
        data.with_context(|| format!("{} • page {}", source.name, local + 1))
    }
}
