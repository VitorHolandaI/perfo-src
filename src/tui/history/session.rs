//! Starting, stopping and loading saved recordings.

use std::time::Instant;

/// Process depths the picker cycles through. `0` means every process the
/// snapshot carries, which on this class of machine is a few hundred.
///
/// htop has no top-N at all -- it draws the whole list and you scroll -- so
/// the ceiling here is a size decision, not a fidelity one: the process table
/// is ~99% of a recorded sample's bytes.
pub const PROCESS_DEPTHS: [usize; 5] = [8, 30, 50, 100, 0];

/// Picker rows: one checkbox per subsystem the mask carries, the
/// process-depth stepper, the duration stepper, then START and CANCEL.
/// `modals::tests::the_picker_rows_line_up_with_the_mask_flags` pins these to
/// the mask, so adding a flag there fails here rather than silently pointing
/// the depth row at the new checkbox.
pub const DEPTH_ROW_IDX: usize = 7;
pub const DURATION_ROW_IDX: usize = 8;
pub const START_BUTTON_IDX: usize = 9;
pub const CANCEL_BUTTON_IDX: usize = 10;
pub const RECORD_MODAL_SLOTS: usize = 11;

/// The depth a recording starts at, overridable so the widget and the TUI can
/// be pointed at the same value from one place.
pub fn default_process_depth() -> usize {
    std::env::var("PERFO_RECORD_DEPTH")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(30)
}

/// How a depth reads in the picker and in the saved recording's focus label.
pub fn process_depth_label(depth: usize) -> String {
    if depth == 0 {
        "all".to_string()
    } else {
        depth.to_string()
    }
}

use super::HistorySample;
use super::HistoryState;

impl HistoryState {
    pub fn stop_and_save_session(&mut self) {
        if !self.is_session_recording || self.session_record_count == 0 {
            self.is_session_recording = false;
            if let Some(spool) = self.session_spool.take() {
                let _ = spool.discard();
            }
            self.session_record_count = 0;
            return;
        }
        self.is_session_recording = false;
        let dur = self.session_record_count as u64;
        let Some(spool) = self.session_spool.take() else {
            self.export_status = Some((
                "Failed to save: the session had no spool open".to_string(),
                Instant::now(),
            ));
            self.session_record_count = 0;
            return;
        };
        // The depth belongs in the focus label: two recordings of the same
        // subsystems are not comparable if one kept 8 processes and the other
        // kept every one.
        let focus = format!(
            "{} @{}p",
            self.recording_mask.summary(),
            process_depth_label(self.record_process_depth)
        );
        match spool.finish(dur, &focus) {
            Ok(meta) => {
                let rec_id = meta.id.clone();
                let dur_str = meta.duration.clone();
                let _ = self.load_session(&rec_id);
                if !self.loaded_samples.is_empty() {
                    self.scrub_index = Some(self.loaded_samples.len() - 1);
                }
                self.export_status = Some((
                    format!("Saved session: {} ({}) [{}]", rec_id, dur_str, focus),
                    Instant::now(),
                ));
            }
            Err(e) => {
                self.export_status = Some((format!("Failed to save: {}", e), Instant::now()));
            }
        }
        self.session_record_count = 0;
    }

    pub fn open_record_modal(&mut self) {
        self.record_modal = true;
        self.record_modal_idx = 0;
    }

    pub fn close_record_modal(&mut self) {
        self.record_modal = false;
    }

    pub fn record_modal_next(&mut self) {
        self.record_modal_idx = (self.record_modal_idx + 1) % RECORD_MODAL_SLOTS;
    }

    pub fn record_modal_prev(&mut self) {
        self.record_modal_idx = if self.record_modal_idx == 0 {
            RECORD_MODAL_SLOTS - 1
        } else {
            self.record_modal_idx - 1
        };
    }

    /// Steps to the next depth preset, wrapping. A depth that came from
    /// `PERFO_RECORD_DEPTH` and is not one of the presets enters the list at
    /// the first preset above it, so cycling never silently loses it.
    pub fn cycle_process_depth(&mut self, forward: bool) {
        let current = PROCESS_DEPTHS
            .iter()
            .position(|d| *d == self.record_process_depth);
        let next = match (current, forward) {
            (Some(i), true) => (i + 1) % PROCESS_DEPTHS.len(),
            (Some(i), false) => (i + PROCESS_DEPTHS.len() - 1) % PROCESS_DEPTHS.len(),
            (None, _) => PROCESS_DEPTHS
                .iter()
                .position(|d| *d > self.record_process_depth)
                .unwrap_or(0),
        };
        self.record_process_depth = PROCESS_DEPTHS[next];
    }

    pub fn toggle_record_mask_item(&mut self, idx: usize) {
        let count = self.recording_mask.count();
        let target = match idx {
            0 => &mut self.recording_mask.cpu,
            1 => &mut self.recording_mask.mem,
            2 => &mut self.recording_mask.io,
            3 => &mut self.recording_mask.net,
            4 => &mut self.recording_mask.gpu,
            5 => &mut self.recording_mask.npu,
            6 => &mut self.recording_mask.temp,
            _ => return,
        };
        if !*target || count > 1 {
            *target = !*target;
        }
    }

    /// Starts recording for the picked duration. An invalid custom duration
    /// keeps the picker open on the duration row and says what is wrong.
    pub fn start_session_recording(&mut self) {
        let target = match self.chosen_record_samples() {
            Ok(target) => target,
            Err(e) => {
                self.record_modal_idx = DURATION_ROW_IDX;
                self.export_status = Some((e, Instant::now()));
                return;
            }
        };
        self.target_record_seconds = target;
        self.record_modal = false;
        // Token por gravacao; nomeia o arquivo do spool.
        let token = format!(
            "tui-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        );
        match crate::recordings::spool::SpoolWriter::create(&token) {
            Ok(spool) => self.session_spool = Some(spool),
            Err(e) => {
                // Sem lugar para escrever nao ha gravacao. Dizer agora e muito
                // melhor que descobrir no fim, com a sessao toda perdida.
                self.export_status = Some((format!("Cannot start recording: {e}"), Instant::now()));
                self.is_session_recording = false;
                return;
            }
        }
        self.session_record_count = 0;
        self.is_session_recording = true;
        let summary = self.recording_mask.summary();
        self.export_status = Some((
            format!(
                "Recording session [{} @{}p, {} min] started...",
                summary,
                process_depth_label(self.record_process_depth),
                target / 60
            ),
            Instant::now(),
        ));
    }

    pub fn toggle_session_recording(&mut self) {
        if self.is_session_recording {
            self.stop_and_save_session();
        } else {
            self.open_record_modal();
        }
    }

    pub fn open_sessions_modal(&mut self) {
        self.refresh_saved_recordings();
        self.selected_session_idx = 0;
        self.sessions_modal = true;
    }

    pub fn refresh_saved_recordings(&mut self) {
        self.saved_recordings = crate::recordings::get_recordings_list();
        if self.saved_recordings.is_empty() {
            self.selected_session_idx = 0;
        } else if self.selected_session_idx >= self.saved_recordings.len() {
            self.selected_session_idx = self.saved_recordings.len() - 1;
        }
    }

    pub fn close_sessions_modal(&mut self) {
        self.sessions_modal = false;
    }

    pub fn modal_next(&mut self) {
        if !self.saved_recordings.is_empty() {
            self.selected_session_idx =
                (self.selected_session_idx + 1).min(self.saved_recordings.len() - 1);
        }
    }

    pub fn modal_prev(&mut self) {
        if self.selected_session_idx > 0 {
            self.selected_session_idx -= 1;
        }
    }

    pub fn modal_load_selected(&mut self) {
        if let Some(meta) = self.saved_recordings.get(self.selected_session_idx) {
            let id = meta.id.clone();
            if let Err(e) = self.load_session(&id) {
                self.export_status = Some((format!("Load error: {}", e), Instant::now()));
            }
        }
    }

    pub fn modal_delete_selected(&mut self) {
        if let Some(meta) = self.saved_recordings.get(self.selected_session_idx) {
            let id = meta.id.clone();
            let _ = crate::recordings::delete_recording_by_id(&id);
            self.export_status = Some((format!("Deleted session {}", id), Instant::now()));
            self.refresh_saved_recordings();
        }
    }

    pub fn load_session(&mut self, id: &str) -> Result<(), String> {
        // A serie reduzida, nao o arquivo. Carregar a gravacao inteira para
        // mostrar a lista de processos de UM instante custava 9,4x o tamanho
        // do arquivo: 4,55 GB para 485 MB, medido em examples/replay_cost.rs.
        // As listas de processo vem por janela, em replay_processes.
        let mut doc = crate::recordings::timeline_series(id).map_err(|e| e.to_string())?;
        // take e nao clone: clonar o array de amostras dobrava o pico, e o
        // documento nao e usado depois disso a nao ser pelo cabecalho.
        let samples: Vec<HistorySample> = serde_json::from_value(doc["samples"].take())
            .map_err(|e| format!("Failed to parse samples: {}", e))?;
        if samples.is_empty() {
            return Err("Session has no samples".to_string());
        }
        let rec_id = doc["id"].as_str().unwrap_or(id).to_string();
        let duration_label = doc["duration_label"].as_str().unwrap_or("").to_string();
        let title = format!("{rec_id} ({duration_label})");
        self.loaded_session_path = crate::recordings::recording_path_for_target(id).ok();
        self.replay_processes.clear();
        self.loaded_session_id = Some(rec_id);
        self.loaded_session_title = Some(title);
        self.loaded_samples = samples;
        self.scrub_index = Some(0);
        self.playing = false;
        self.sessions_modal = false;
        self.export_status = Some((format!("Loaded replay {}", id), Instant::now()));
        Ok(())
    }
}
