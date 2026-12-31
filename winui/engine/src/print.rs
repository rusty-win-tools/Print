#[path = r"..\..\..\src\document.rs"]
pub mod document;
#[path = r"..\..\..\src\labels.rs"]
pub mod labels;
#[path = r"..\..\..\src\layout.rs"]
pub mod layout;
#[path = r"..\..\..\src\output.rs"]
pub mod output;
#[path = r"..\..\..\src\printer\mod.rs"]
pub mod printer;
#[path = r"..\..\..\src\render.rs"]
pub mod render;

pub mod worker {
    use anyhow::{Result, ensure};
    use std::sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    };

    #[derive(Default)]
    pub struct Control {
        stopped: AtomicBool,
        status: Mutex<String>,
    }

    impl Control {
        pub fn check(&self) -> Result<()> {
            ensure!(
                !self.stopped.load(Ordering::Relaxed),
                "Operation cancelled."
            );
            Ok(())
        }

        pub fn stop(&self) {
            self.stopped.store(true, Ordering::Relaxed);
        }

        pub fn update(&self, label: impl Into<String>) {
            *self.status.lock().unwrap_or_else(|e| e.into_inner()) = label.into();
        }

        pub fn status(&self) -> String {
            self.status
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        }
    }
}
