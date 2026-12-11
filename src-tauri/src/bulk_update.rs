use std::sync::Mutex;

use serde::Serialize;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdateStatus {
    status: &'static str,
    stage: &'static str,
    completed: usize,
    total: usize,
    generation: u64,
    erogamescape_failed: bool,
    pub(crate) vndb_waiting: bool,
    vndb_counts_ready: bool,
    vndb_found: usize,
    vndb_missing: usize,
    vndb_invalid: usize,
    vndb_failed: usize,
    vndb_unprocessed: usize,
}

impl Default for UpdateStatus {
    fn default() -> Self {
        Self {
            status: "idle",
            stage: "preparing",
            completed: 0,
            total: 0,
            generation: 0,
            erogamescape_failed: false,
            vndb_waiting: false,
            vndb_counts_ready: false,
            vndb_found: 0,
            vndb_missing: 0,
            vndb_invalid: 0,
            vndb_failed: 0,
            vndb_unprocessed: 0,
        }
    }
}

#[derive(Default)]
struct State {
    update: UpdateStatus,
    operations: usize,
    exiting: bool,
}

#[derive(Default)]
pub(crate) struct Coordinator {
    state: Mutex<State>,
}

pub(crate) struct Operation<'a>(&'a Coordinator);

impl Coordinator {
    pub(crate) fn status(&self) -> Result<UpdateStatus, String> {
        self.state
            .lock()
            .map(|state| state.update.clone())
            .map_err(|error| error.to_string())
    }

    pub(crate) fn begin_operation(&self) -> Result<Operation<'_>, String> {
        let mut state = self.state.lock().map_err(|error| error.to_string())?;
        if state.exiting || state.update.status == "running" {
            return Err("operation_unavailable".into());
        }
        state.operations += 1;
        Ok(Operation(self))
    }

    pub(crate) fn begin_update(&self, generation: u64) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|error| error.to_string())?;
        if state.update.generation != generation {
            return Err("stale_update_request".into());
        }
        if state.exiting {
            return Err("shutting_down".into());
        }
        if state.update.status == "running" {
            return Err("already_running".into());
        }
        if state.operations != 0 {
            return Err("operation_in_progress".into());
        }
        state.update = UpdateStatus {
            status: "running",
            generation: state.update.generation + 1,
            ..UpdateStatus::default()
        };
        Ok(())
    }

    pub(crate) fn resolve_update_start(&self, generation: u64) -> Result<bool, String> {
        let mut state = self.state.lock().map_err(|error| error.to_string())?;
        if state.update.generation != generation || state.update.status == "running" {
            return Ok(false);
        }
        state.update = UpdateStatus {
            status: "failed",
            generation: generation + 1,
            ..UpdateStatus::default()
        };
        Ok(true)
    }

    pub(crate) fn progress(
        &self,
        stage: &'static str,
        completed: usize,
        total: usize,
    ) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|error| error.to_string())?;
        state.update.stage = stage;
        state.update.completed = completed;
        state.update.total = total;
        Ok(())
    }

    pub(crate) fn erogamescape_failed(&self) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|error| error.to_string())?;
        state.update.erogamescape_failed = true;
        Ok(())
    }

    pub(crate) fn finish_update(&self, success: bool) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|error| error.to_string())?;
        state.update.status = if success { "success" } else { "failed" };
        Ok(())
    }

    pub(crate) fn vndb_progress(
        &self,
        counts: crate::vndb::Counts,
        total: usize,
    ) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|error| error.to_string())?;
        state.update.stage = "vndb";
        state.update.completed = counts.found + counts.missing + counts.invalid + counts.failed;
        state.update.total = total;
        state.update.vndb_counts_ready = true;
        state.update.vndb_found = counts.found;
        state.update.vndb_missing = counts.missing;
        state.update.vndb_invalid = counts.invalid;
        state.update.vndb_failed = counts.failed;
        state.update.vndb_unprocessed = counts.unprocessed;
        Ok(())
    }

    pub(crate) fn begin_exit(&self) -> Result<bool, String> {
        let mut state = self.state.lock().map_err(|error| error.to_string())?;
        if state.exiting || state.update.status == "running" {
            return Ok(false);
        }
        state.exiting = true;
        Ok(true)
    }

    pub(crate) fn exit_failed(&self) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|error| error.to_string())?;
        state.exiting = false;
        Ok(())
    }
}

impl Drop for Operation<'_> {
    fn drop(&mut self) {
        match self.0.state.lock() {
            Ok(mut state) => state.operations -= 1,
            Err(error) => eprintln!("Failed to release bulk update operation: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    #[test]
    fn update_and_user_operations_exclude_one_another() {
        let coordinator = Coordinator::default();
        let operation = coordinator.begin_operation().unwrap();
        assert_eq!(
            coordinator.begin_update(0),
            Err("operation_in_progress".into())
        );
        drop(operation);
        coordinator.begin_update(0).unwrap();
        assert!(coordinator.begin_operation().is_err());
        assert!(!coordinator.begin_exit().unwrap());
        coordinator.finish_update(false).unwrap();
        assert!(coordinator.begin_operation().is_ok());
    }

    #[test]
    fn exit_blocks_update_until_failure_is_recovered() {
        let coordinator = Coordinator::default();
        assert!(coordinator.begin_exit().unwrap());
        assert!(!coordinator.begin_exit().unwrap());
        assert_eq!(coordinator.begin_update(0), Err("shutting_down".into()));
        coordinator.exit_failed().unwrap();
        coordinator.begin_update(0).unwrap();
    }

    #[test]
    fn concurrent_exit_and_update_cannot_both_start() {
        let coordinator = Arc::new(Coordinator::default());
        let barrier = Arc::new(Barrier::new(3));
        let updater = {
            let coordinator = Arc::clone(&coordinator);
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                coordinator.begin_update(0).is_ok()
            })
        };
        let exiting = {
            let coordinator = Arc::clone(&coordinator);
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                coordinator.begin_exit().unwrap()
            })
        };
        barrier.wait();
        assert_ne!(updater.join().unwrap(), exiting.join().unwrap());
    }

    #[test]
    fn resolving_a_missing_start_rejects_late_requests() {
        let coordinator = Coordinator::default();
        assert!(coordinator.resolve_update_start(0).unwrap());
        assert_eq!(
            coordinator.begin_update(0),
            Err("stale_update_request".into())
        );
        assert_eq!(coordinator.status().unwrap().status, "failed");
        coordinator.begin_update(1).unwrap();
    }

    #[test]
    fn resolving_a_start_does_not_stop_an_accepted_update() {
        let coordinator = Coordinator::default();
        coordinator.begin_update(0).unwrap();
        assert!(!coordinator.resolve_update_start(0).unwrap());
        assert_eq!(coordinator.status().unwrap().status, "running");
    }

    #[test]
    fn concurrent_start_and_resolution_cannot_both_win() {
        let coordinator = Arc::new(Coordinator::default());
        let barrier = Arc::new(Barrier::new(3));
        let updater = {
            let coordinator = Arc::clone(&coordinator);
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                coordinator.begin_update(0).is_ok()
            })
        };
        let resolver = {
            let coordinator = Arc::clone(&coordinator);
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                coordinator.resolve_update_start(0).unwrap()
            })
        };
        barrier.wait();
        assert_ne!(updater.join().unwrap(), resolver.join().unwrap());
    }
}
