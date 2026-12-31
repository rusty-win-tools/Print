mod gdi;

use anyhow::{Context, Result, bail, ensure};
pub use gdi::print;
use std::{
    io,
    mem::{align_of, size_of},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_INSUFFICIENT_BUFFER},
    Graphics::Printing::*,
};

#[derive(Clone)]
pub struct Device {
    pub name: String,
    pub port: String,
    pub driver: String,
    pub location: String,
    pub status: String,
    pub paused: bool,
    pub default: bool,
    pub jobs: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobKey {
    pub id: u32,
    pub owner: String,
    pub document: String,
    pub submitted: String,
}

pub struct Job {
    pub key: JobKey,
    pub position: u32,
    pub status: String,
    pub pages: u32,
    pub printed: u32,
    pub bytes: u32,
    pub paused: bool,
}

#[derive(Default)]
pub struct Snapshot {
    pub devices: Vec<Device>,
    pub selected: Option<String>,
    pub jobs: Vec<Job>,
    pub warning: Option<String>,
    pub queue_error: Option<String>,
}

impl Snapshot {
    pub fn device(&self) -> Option<&Device> {
        self.devices
            .iter()
            .find(|p| Some(&p.name) == self.selected.as_ref())
    }
}

fn wide(value: &str) -> Result<Vec<u16>> {
    ensure!(
        !value.is_empty() && !value.contains('\0'),
        "Invalid printer or port name"
    );
    Ok(value.encode_utf16().chain([0]).collect())
}

fn check(ok: i32) -> Result<()> {
    if ok == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

struct Handle(PRINTER_HANDLE);

impl Handle {
    fn open(name: &[u16], administer: bool) -> Result<Self> {
        let mut handle = PRINTER_HANDLE::default();
        let defaults = PRINTER_DEFAULTSW {
            DesiredAccess: if administer {
                PRINTER_ACCESS_ADMINISTER | PRINTER_ACCESS_USE
            } else {
                PRINTER_ACCESS_USE
            },
            ..Default::default()
        };
        check(unsafe { OpenPrinterW(name.as_ptr(), &mut handle, &defaults) }).context(
            if administer {
                "Cannot administer this printer. Check Manage printers permission."
            } else {
                "Cannot open this printer"
            },
        )?;
        Ok(Self(handle))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            ClosePrinter(self.0);
        }
    }
}

// Spooler records contain pointers into the caller's buffer. Keep it aligned and
// alive while copying all records and strings, and retry if the queue grows.
struct Buffer {
    words: Vec<u64>,
    count: usize,
}

impl Buffer {
    fn fetch(mut call: impl FnMut(*mut u8, u32, &mut u32, &mut u32) -> i32) -> Result<Self> {
        let mut words: Vec<u64> = Vec::new();
        for _ in 0..4 {
            let (mut needed, mut count) = (0, 0);
            let pointer = if words.is_empty() {
                null_mut()
            } else {
                words.as_mut_ptr().cast()
            };
            if call(pointer, (words.len() * 8) as u32, &mut needed, &mut count) != 0 {
                return Ok(Self {
                    words,
                    count: count as usize,
                });
            }
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) {
                return Err(error.into());
            }
            ensure!(
                (1..=64 << 20).contains(&needed),
                "Windows spooler data exceeds 64 MiB"
            );
            words.resize((needed as usize).div_ceil(8), 0);
        }
        bail!("Printer list or queue changed repeatedly. Refresh and try again.")
    }

    unsafe fn records<T>(&self) -> Result<&[T]> {
        ensure!(
            align_of::<T>() <= align_of::<u64>()
                && self.count <= self.words.len() * 8 / size_of::<T>(),
            "Windows returned an invalid printer record count"
        );
        // Callers must use the same Windows information level as the query.
        Ok(unsafe { std::slice::from_raw_parts(self.words.as_ptr().cast::<T>(), self.count) })
    }

    fn string(&self, p: *const u16) -> Result<String> {
        if p.is_null() {
            return Ok(String::new());
        }
        let offset = (p as usize).wrapping_sub(self.words.as_ptr() as usize);
        ensure!(
            offset < self.words.len() * 8 && offset.is_multiple_of(2),
            "Invalid Windows spooler string address"
        );
        let text = unsafe {
            std::slice::from_raw_parts(
                self.words.as_ptr().cast::<u16>().add(offset / 2),
                self.words.len() * 4 - offset / 2,
            )
        };
        let end = text
            .iter()
            .position(|c| *c == 0)
            .context("Unterminated Windows spooler string")?;
        Ok(String::from_utf16(&text[..end])?)
    }

    fn jobs(&self) -> Result<Vec<Job>> {
        let mut jobs = Vec::new();
        for info in unsafe { self.records::<JOB_INFO_2W>()? } {
            let date = info.Submitted;
            let submitted = format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} UTC",
                date.wYear,
                date.wMonth,
                date.wDay,
                date.wHour,
                date.wMinute,
                date.wSecond,
                date.wMilliseconds
            );
            let driver = self.string(info.pStatus)?;
            jobs.push(Job {
                key: JobKey {
                    id: info.JobId,
                    owner: self.string(info.pUserName)?,
                    document: self.string(info.pDocument)?,
                    submitted,
                },
                position: info.Position,
                pages: info.TotalPages,
                printed: info.PagesPrinted,
                bytes: info.Size,
                status: if driver.trim().is_empty() {
                    job_status(info.Status)
                } else {
                    driver
                },
                paused: info.Status & JOB_STATUS_PAUSED != 0,
            });
        }
        Ok(jobs)
    }
}

fn describe(mut bits: u32, labels: &[(u32, &str)], empty: &str) -> String {
    let mut result = Vec::new();
    for &(mask, label) in labels {
        if bits & mask != 0 {
            bits &= !mask;
            result.push(label.to_string());
        }
    }
    if bits != 0 {
        result.push(format!("0x{bits:X}"));
    }
    if result.is_empty() {
        empty.into()
    } else {
        result.join(" • ")
    }
}

pub fn printer_status(flags: u32) -> String {
    describe(
        flags,
        &[
            (PRINTER_STATUS_PAUSED, "Paused"),
            (PRINTER_STATUS_OFFLINE, "Offline"),
            (PRINTER_STATUS_ERROR, "Error"),
            (PRINTER_STATUS_PENDING_DELETION, "Deleting"),
            (PRINTER_STATUS_PAPER_JAM, "Paper jam"),
            (PRINTER_STATUS_PAPER_OUT, "Out of paper"),
            (PRINTER_STATUS_PAPER_PROBLEM, "Paper problem"),
            (PRINTER_STATUS_MANUAL_FEED, "Manual feed"),
            (PRINTER_STATUS_BUSY, "Busy"),
            (PRINTER_STATUS_PRINTING, "Printing"),
            (PRINTER_STATUS_IO_ACTIVE, "I/O active"),
            (PRINTER_STATUS_OUTPUT_BIN_FULL, "Output bin full"),
            (PRINTER_STATUS_NOT_AVAILABLE, "Not available"),
            (PRINTER_STATUS_WAITING, "Waiting"),
            (PRINTER_STATUS_PROCESSING, "Processing"),
            (PRINTER_STATUS_INITIALIZING, "Initializing"),
            (PRINTER_STATUS_WARMING_UP, "Warming up"),
            (PRINTER_STATUS_TONER_LOW, "Low toner"),
            (PRINTER_STATUS_NO_TONER, "No toner"),
            (PRINTER_STATUS_PAGE_PUNT, "Page too complex"),
            (PRINTER_STATUS_USER_INTERVENTION, "Attention required"),
            (PRINTER_STATUS_OUT_OF_MEMORY, "Out of memory"),
            (PRINTER_STATUS_DOOR_OPEN, "Door open"),
            (PRINTER_STATUS_SERVER_UNKNOWN, "Server unknown"),
            (PRINTER_STATUS_POWER_SAVE, "Power saving"),
            (PRINTER_STATUS_SERVER_OFFLINE, "Server offline"),
            (PRINTER_STATUS_DRIVER_UPDATE_NEEDED, "Driver update needed"),
        ],
        "No issues reported",
    )
}

pub fn job_status(flags: u32) -> String {
    describe(
        flags,
        &[
            (JOB_STATUS_PAUSED, "Paused"),
            (JOB_STATUS_ERROR, "Error"),
            (JOB_STATUS_DELETING, "Deleting"),
            (JOB_STATUS_SPOOLING, "Spooling"),
            (JOB_STATUS_PRINTING, "Printing"),
            (JOB_STATUS_OFFLINE, "Offline"),
            (JOB_STATUS_PAPEROUT, "Out of paper"),
            (JOB_STATUS_PRINTED, "Printed"),
            (JOB_STATUS_DELETED, "Deleted"),
            (JOB_STATUS_BLOCKED_DEVQ, "Blocked"),
            (JOB_STATUS_USER_INTERVENTION, "Attention required"),
            (JOB_STATUS_RESTART, "Restarting"),
            (JOB_STATUS_COMPLETE, "Complete"),
            (JOB_STATUS_RETAINED, "Retained"),
            (JOB_STATUS_RENDERING_LOCALLY, "Rendering"),
        ],
        "Queued",
    )
}

fn default_name() -> Result<Option<String>> {
    let mut name = vec![0u16; 32_768];
    let mut len = name.len() as u32;
    if unsafe { GetDefaultPrinterW(name.as_mut_ptr(), &mut len) } == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) {
            return Ok(None);
        }
        return Err(error.into());
    }
    let end = name
        .iter()
        .position(|c| *c == 0)
        .context("Invalid default printer name")?;
    Ok(Some(String::from_utf16(&name[..end])?))
}

fn queue(printer: &str) -> Result<Vec<Job>> {
    let handle = Handle::open(&wide(printer)?, false)?;
    let buffer = Buffer::fetch(|p, len, need, count| unsafe {
        EnumJobsW(handle.0, 0, 4097, 2, p, len, need, count)
    })?;
    ensure!(
        buffer.count <= 4096,
        "Queue exceeds 4,096 jobs. Use Windows Settings."
    );
    buffer.jobs()
}

pub fn snapshot(previous: Option<String>) -> Result<Snapshot> {
    let mut result = Snapshot::default();
    let default = default_name().unwrap_or_else(|e| {
        result.warning = Some(format!("Cannot read Windows default printer: {e:#}"));
        None
    });
    let data = Buffer::fetch(|p, len, need, count| unsafe {
        EnumPrintersW(
            PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS,
            null(),
            2,
            p,
            len,
            need,
            count,
        )
    })
    .context("Cannot list Windows printers. Check the Print Spooler service.")?;
    for info in unsafe { data.records::<PRINTER_INFO_2W>()? } {
        let name = data.string(info.pPrinterName)?;
        let offline = info.Attributes & PRINTER_ATTRIBUTE_WORK_OFFLINE != 0;
        result.devices.push(Device {
            default: default
                .as_ref()
                .is_some_and(|n| n.eq_ignore_ascii_case(&name)),
            name,
            port: data.string(info.pPortName)?,
            driver: data.string(info.pDriverName)?,
            location: data.string(info.pLocation)?,
            jobs: info.cJobs,
            paused: info.Status & PRINTER_STATUS_PAUSED != 0,
            status: printer_status(info.Status | if offline { PRINTER_STATUS_OFFLINE } else { 0 }),
        });
    }
    result
        .devices
        .sort_by_cached_key(|p| (!p.default, p.name.to_lowercase()));
    result.selected = match previous {
        Some(name) if result.devices.iter().any(|p| p.name == name) => Some(name),
        Some(_) => {
            result.warning =
                Some("Selected printer is no longer installed. Choose another printer.".into());
            None
        }
        None => result.devices.first().map(|p| p.name.clone()),
    };
    if let Some(name) = &result.selected {
        match queue(name) {
            Ok(jobs) => result.jobs = jobs,
            Err(e) => result.queue_error = Some(format!("Cannot read this queue: {e:#}")),
        }
    }
    Ok(result)
}

#[derive(Clone, Copy)]
pub enum JobAction {
    Pause,
    Resume,
    Restart,
    Cancel,
}

#[derive(Clone)]
pub enum Action {
    Default,
    Pause,
    Resume,
    Job(JobKey, JobAction),
}

impl Action {
    pub fn title(&self) -> &'static str {
        match self {
            Self::Default => "Set as default",
            Self::Pause => "Pause queue",
            Self::Resume => "Resume queue",
            Self::Job(_, command) => match command {
                JobAction::Pause => "Pause job",
                JobAction::Resume => "Resume job",
                JobAction::Restart => "Restart job",
                JobAction::Cancel => "Cancel job",
            },
        }
    }

    pub fn apply(self, device: &str) -> Result<()> {
        let name = wide(device)?;
        match self {
            Self::Default => check(unsafe { SetDefaultPrinterW(name.as_ptr()) })
                .context("Windows could not set the default printer"),
            Self::Pause | Self::Resume => {
                let handle = Handle::open(&name, true)?;
                let command = if matches!(self, Self::Pause) {
                    PRINTER_CONTROL_PAUSE
                } else {
                    PRINTER_CONTROL_RESUME
                };
                check(unsafe { SetPrinterW(handle.0, 0, null(), command) })
                    .context("Printer rejected the queue command")
            }
            Self::Job(key, action) => {
                let handle = Handle::open(&name, false)?;
                let result = Buffer::fetch(|p, len, need, count| {
                    *count = 1;
                    unsafe { GetJobW(handle.0, key.id, 2, p, len, need) }
                })
                .context("Cannot recheck the selected job; it may have finished")?;
                let jobs = result.jobs()?;
                ensure!(
                    jobs.first().is_some_and(|j| j.key == key),
                    "Job changed since selection. Refresh and select it again."
                );
                let command = match action {
                    JobAction::Pause => JOB_CONTROL_PAUSE,
                    JobAction::Resume => JOB_CONTROL_RESUME,
                    JobAction::Restart => JOB_CONTROL_RESTART,
                    JobAction::Cancel => JOB_CONTROL_DELETE,
                };
                check(unsafe { SetJobW(handle.0, key.id, 0, null(), command) })
                    .context("Job command failed. Check job state, ownership and Manage documents permission.")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_spooler_record_copies_owner_and_job_status_and_rejects_bad_pointers() {
        let mut buffer = Buffer {
            words: vec![0; 80],
            count: 1,
        };
        let raw = buffer.words.as_mut_ptr();
        let user: Vec<u16> = "Test user".encode_utf16().chain([0]).collect();
        unsafe {
            let owner = raw.add(60).cast::<u16>();
            std::ptr::copy_nonoverlapping(user.as_ptr(), owner, user.len());
            raw.cast::<JOB_INFO_2W>().write(JOB_INFO_2W {
                JobId: 123,
                Status: JOB_STATUS_PAUSED | JOB_STATUS_ERROR,
                pUserName: owner,
                TotalPages: 5,
                PagesPrinted: 1,
                ..Default::default()
            });
        }
        let job = buffer.jobs().unwrap().pop().unwrap();
        assert_eq!((job.key.id, job.printed, job.pages), (123, 1, 5));
        assert_eq!(job.key.owner, "Test user");
        assert_eq!(job.status, "Paused • Error");
        assert!(job.paused);
        assert!(buffer.string(user.as_ptr()).is_err());
        assert_eq!(
            printer_status(PRINTER_STATUS_OFFLINE | PRINTER_STATUS_PAPER_JAM),
            "Offline • Paper jam"
        );
    }
}
