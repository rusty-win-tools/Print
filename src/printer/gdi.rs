use super::{Device, Handle, wide};
use crate::{
    layout::{Duplex, Paper, Plan, Stock},
    render::{OUTPUT_DPI, Renderer},
    worker::Control,
};
use anyhow::{Context, Result, ensure};
use image::RgbImage;
use std::{
    io,
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Graphics::{Gdi::*, Printing::DocumentPropertiesW},
        Storage::Xps::{
            AbortDoc, DC_DUPLEX, DOCINFOW, DeviceCapabilitiesW, EndDoc, EndPage, StartDocW,
            StartPage,
        },
    },
    core::w,
};

fn requested(stock: Stock) -> (i16, i16, i16) {
    let paper = match stock.paper {
        Paper::Letter => DMPAPER_LETTER,
        Paper::A4 => DMPAPER_A4,
    };
    let orientation = if stock.landscape {
        DMORIENT_LANDSCAPE
    } else {
        DMORIENT_PORTRAIT
    };
    let duplex = match stock.duplex {
        Duplex::Single => DMDUP_SIMPLEX,
        Duplex::Short => DMDUP_HORIZONTAL,
        Duplex::Long => DMDUP_VERTICAL,
    };
    (paper as i16, orientation as i16, duplex)
}

fn apply_mode(mode: &mut DEVMODEW, stock: Stock) {
    let (paper, orientation, duplex) = requested(stock);
    mode.dmFields &= !(DM_PAPERWIDTH | DM_PAPERLENGTH | DM_FORMNAME);
    mode.dmFields |= DM_PAPERSIZE | DM_ORIENTATION | DM_DUPLEX | DM_COPIES | DM_SCALE;
    mode.Anonymous1.Anonymous1.dmPaperSize = paper;
    mode.Anonymous1.Anonymous1.dmOrientation = orientation;
    mode.Anonymous1.Anonymous1.dmCopies = 1;
    mode.Anonymous1.Anonymous1.dmScale = 100;
    mode.dmDuplex = duplex;
}

fn verify_mode(mode: &DEVMODEW, stock: Stock) -> Result<()> {
    let printer = unsafe { mode.Anonymous1.Anonymous1 };
    let (paper, orientation, duplex) = requested(stock);
    ensure!(
        printer.dmPaperSize == paper && printer.dmOrientation == orientation,
        "Driver did not accept the requested paper or orientation"
    );
    ensure!(
        (mode.dmFields & DM_DUPLEX == 0 && stock.duplex == Duplex::Single)
            || (mode.dmFields & DM_DUPLEX != 0 && mode.dmDuplex == duplex),
        "Driver did not accept {}. Export PDF instead.",
        stock.duplex.name()
    );
    ensure!(
        mode.dmFields & DM_COPIES == 0 || printer.dmCopies == 1,
        "Driver did not accept one copy"
    );
    ensure!(
        mode.dmFields & DM_SCALE == 0 || printer.dmScale == 100,
        "Driver would rescale the sheet"
    );
    Ok(())
}

struct ContextHandle {
    dc: HDC,
    active: bool,
}

impl Drop for ContextHandle {
    fn drop(&mut self) {
        unsafe {
            if self.active {
                AbortDoc(self.dc);
            }
            DeleteDC(self.dc);
        }
    }
}

impl ContextHandle {
    fn new(device: &Device, stock: Stock) -> Result<Self> {
        let name = wide(&device.name)?;
        let handle = Handle::open(&name, false)?;
        // DocumentProperties also returns the driver's private data after DEVMODEW.
        // Negotiate a per-job copy; never write printer preferences or registry defaults.
        let bytes = unsafe {
            DocumentPropertiesW(null_mut(), handle.0, name.as_ptr(), null_mut(), null(), 0)
        };
        ensure!(
            (size_of::<DEVMODEW>() as i32..=1 << 20).contains(&bytes),
            "Cannot read the printer driver's configuration size (driver result {bytes})"
        );
        let mut data = vec![0u64; (bytes as usize).div_ceil(8)];
        let mode = data.as_mut_ptr().cast::<DEVMODEW>();
        unsafe {
            ensure!(
                DocumentPropertiesW(
                    null_mut(),
                    handle.0,
                    name.as_ptr(),
                    mode,
                    null(),
                    DM_OUT_BUFFER
                ) == 1,
                "Driver did not return a printer configuration"
            );
            ensure!(
                (*mode).dmSize as usize >= size_of::<DEVMODEW>()
                    && (*mode).dmSize as usize + (*mode).dmDriverExtra as usize <= bytes as usize,
                "Driver returned an unsupported DEVMODE"
            );
            if stock.duplex != Duplex::Single {
                let port = wide(&device.port)?;
                ensure!(
                    DeviceCapabilitiesW(name.as_ptr(), port.as_ptr(), DC_DUPLEX, null_mut(), mode)
                        == 1,
                    "This driver does not report automatic duplex support. Export PDF for manual duplex."
                );
            }
            apply_mode(&mut *mode, stock);
            ensure!(
                DocumentPropertiesW(
                    null_mut(),
                    handle.0,
                    name.as_ptr(),
                    mode,
                    mode,
                    DM_OUT_BUFFER | DM_IN_BUFFER
                ) == 1,
                "Driver rejected the requested print settings"
            );
            verify_mode(&*mode, stock)?;
            let dc = CreateDCW(w!("WINSPOOL"), name.as_ptr(), null(), mode);
            if dc.is_null() {
                return Err(io::Error::last_os_error())
                    .context("Cannot create the printer drawing context");
            }
            Ok(Self { dc, active: false })
        }
    }

    fn page_box(&self, stock: Stock) -> Result<[i32; 4]> {
        let caps = |field: u32| unsafe { GetDeviceCaps(self.dc, field as i32) };
        let (w, h) = (caps(PHYSICALWIDTH), caps(PHYSICALHEIGHT));
        let (x, y) = (caps(PHYSICALOFFSETX), caps(PHYSICALOFFSETY));
        let (dpi_x, dpi_y) = (caps(LOGPIXELSX), caps(LOGPIXELSY));
        ensure!(
            w > 0 && h > 0 && dpi_x > 0 && dpi_y > 0 && (0..w).contains(&x) && (0..h).contains(&y),
            "Printer did not report usable physical dimensions"
        );
        let (mm_w, mm_h) = stock.mm();
        ensure!(
            (w as f32 * 25.4 / dpi_x as f32 - mm_w).abs() < 2.
                && (h as f32 * 25.4 / dpi_y as f32 - mm_h).abs() < 2.,
            "Driver page size differs from the preview. Check paper and orientation."
        );
        Ok([-x, -y, w, h])
    }
}

fn dib(image: RgbImage) -> (BITMAPINFO, Vec<u8>) {
    let (w, h) = image.dimensions();
    let row = w as usize * 3;
    let stride = row.next_multiple_of(4);
    let mut bytes = vec![0; stride * h as usize];
    for (source, dest) in image
        .as_raw()
        .chunks_exact(row)
        .zip(bytes.chunks_exact_mut(stride))
    {
        for (rgb, bgr) in source
            .as_chunks::<3>()
            .0
            .iter()
            .zip(dest.as_chunks_mut::<3>().0)
        {
            *bgr = [rgb[2], rgb[1], rgb[0]];
        }
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biPlanes: 1,
            biBitCount: 24,
            biWidth: w as i32,
            biHeight: -(h as i32),
            biCompression: BI_RGB,
            biSizeImage: bytes.len() as u32,
            ..Default::default()
        },
        ..Default::default()
    };
    (info, bytes)
}

pub fn print(device: &Device, plan: &Plan, ctl: &Control) -> Result<i32> {
    ctl.check()?;
    let mut session = ContextHandle::new(device, plan.stock)?;
    let [left, top, w, h] = session.page_box(plan.stock)?;
    let name = wide(&format!("Rusty Print • {}", plan.title()))?;
    let document = DOCINFOW {
        cbSize: size_of::<DOCINFOW>() as i32,
        lpszDocName: name.as_ptr(),
        ..Default::default()
    };
    let mut renderer = Renderer::new(plan);
    let mut id = 0;
    for i in 0..plan.sides() {
        ctl.check()?;
        ctl.update(format!("Preparing side {} of {}", i + 1, plan.sides()));
        let bitmap = renderer.side(i, OUTPUT_DPI)?;
        let (info, bytes) = dib(bitmap);
        ctl.check()?;
        let dc = session.dc;
        if !session.active {
            id = unsafe { StartDocW(dc, &document) };
            ensure!(
                id > 0,
                "Printer did not start the job (StartDoc result {id}). The driver may have cancelled."
            );
            session.active = true;
        }
        unsafe {
            ensure!(StartPage(dc) > 0, "Driver could not start side {}", i + 1);
            SetStretchBltMode(dc, HALFTONE);
            SetBrushOrgEx(dc, 0, 0, null_mut());
            let lines = StretchDIBits(
                dc,
                left,
                top,
                w,
                h,
                0,
                0,
                info.bmiHeader.biWidth,
                -info.bmiHeader.biHeight,
                bytes.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            ensure!(
                lines != GDI_ERROR && lines != 0,
                "Driver could not draw side {}",
                i + 1
            );
            ensure!(EndPage(dc) > 0, "Driver could not finish side {}", i + 1);
        }
    }
    ctl.check()?;
    ensure!(
        session.active && unsafe { EndDoc(session.dc) } > 0,
        "Windows did not confirm the end of this print job"
    );
    session.active = false;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn driver_settings_require_landscape_short_edge_without_touching_a_device() {
        let mut mode = DEVMODEW {
            dmFields: DM_PAPERWIDTH | DM_PAPERLENGTH | DM_FORMNAME,
            ..Default::default()
        };
        let stock = Stock {
            paper: Paper::Letter,
            landscape: true,
            duplex: Duplex::Short,
        };
        apply_mode(&mut mode, stock);
        verify_mode(&mode, stock).unwrap();
        assert_eq!(
            mode.dmFields & (DM_PAPERWIDTH | DM_PAPERLENGTH | DM_FORMNAME),
            0
        );
        assert_eq!(mode.dmDuplex, DMDUP_HORIZONTAL);
        mode.dmDuplex = DMDUP_SIMPLEX;
        assert!(verify_mode(&mode, stock).is_err());
    }

    #[test]
    fn dib_is_top_down_bgr_with_four_byte_scan_lines() {
        let image = RgbImage::from_raw(1, 2, vec![10, 20, 30, 40, 50, 60]).unwrap();
        let (info, data) = dib(image);
        assert_eq!(info.bmiHeader.biHeight, -2);
        assert_eq!(data, [30, 20, 10, 0, 60, 50, 40, 0]);
    }
}
