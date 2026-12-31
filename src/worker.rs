use anyhow::{Result, anyhow, ensure};
use pulse_ui::{Latest, egui::Context};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub struct Control {
    stopped: AtomicBool,
    status: Arc<Latest<String>>,
}

impl Control {
    pub fn new(ctx: &Context) -> Self {
        Self {
            stopped: AtomicBool::new(false),
            status: Latest::new(ctx),
        }
    }

    pub fn update(&self, message: impl Into<String>) {
        self.status.post(message.into());
    }

    pub fn check(&self) -> Result<()> {
        ensure!(!self.stopped.load(Ordering::Relaxed), "Operation cancelled");
        Ok(())
    }
}

pub struct Task<T> {
    control: Arc<Control>,
    result: Arc<Latest<Result<T>>>,
    pub label: String,
}

impl<T: Send + 'static> Task<T> {
    pub fn start(
        ctx: &Context,
        label: &str,
        work: impl FnOnce(&Control) -> Result<T> + Send + 'static,
    ) -> Result<Self> {
        let control = Arc::new(Control::new(ctx));
        let ctl = control.clone();
        let result = Latest::new(ctx);
        let sender = result.clone();
        std::thread::Builder::new()
            .name("Print worker".into())
            .spawn(move || {
                sender.post(
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&ctl)))
                        .unwrap_or_else(|_| {
                            Err(anyhow!(
                                "Processing stopped unexpectedly. Check the input and try again."
                            ))
                        }),
                );
            })?;
        Ok(Self {
            control,
            result,
            label: label.into(),
        })
    }

    pub fn stop(&self) {
        self.control.stopped.store(true, Ordering::Relaxed);
    }

    pub fn poll(&mut self) -> Option<Result<T>> {
        if let Some(label) = self.control.status.take() {
            self.label = label;
        }
        self.result.take()
    }
}

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.control.stopped.store(true, Ordering::Relaxed);
    }
}
