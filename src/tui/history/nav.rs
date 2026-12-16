//! Moving the cursor along the timeline, and playback.

use super::{HistorySample, HistorySpan, HistoryState};

impl HistoryState {
    pub fn sample_count(&self) -> usize {
        if self.loaded_session_id.is_some() {
            self.loaded_samples.len()
        } else {
            self.samples.len()
        }
    }

    pub fn get_sample(&self, idx: usize) -> Option<&HistorySample> {
        if self.loaded_session_id.is_some() {
            self.loaded_samples.get(idx)
        } else {
            self.samples.get(idx)
        }
    }

    pub fn last_sample(&self) -> Option<&HistorySample> {
        if self.loaded_session_id.is_some() {
            self.loaded_samples.last()
        } else {
            self.samples.back()
        }
    }

    /// As listas de processo do instante selecionado.
    ///
    /// Ao vivo elas vem da propria amostra; em replay vem do disco, por janela,
    /// porque a gravacao nao esta em RAM. Enquanto a janela nao chegou devolve
    /// vazio, e nao a lista de outro instante.
    pub fn processes_at(&self, idx: usize) -> &[super::HistoryProcess] {
        if self.loaded_session_id.is_some() {
            return self
                .replay_processes
                .get(&idx)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
        }
        self.get_sample(idx)
            .map(|s| s.top_procs.as_slice())
            .unwrap_or(&[])
    }

    /// Le do disco a janela de processos em volta do instante selecionado.
    ///
    /// Chamada a cada tick: so toca o disco quando o indice corrente ainda nao
    /// esta no cache, entao andar dentro da janela ja lida nao custa nada.
    pub fn ensure_replay_window(&mut self) {
        if self.loaded_session_id.is_none() {
            return;
        }
        let idx = self.effective_index();
        if self.replay_processes.contains_key(&idx) {
            return;
        }
        let Some(path) = self.loaded_session_path.clone() else {
            return;
        };

        const WINDOW: usize = 25;
        let Ok((slices, _)) = crate::recordings::recording_window(&path, idx, WINDOW) else {
            // Uma leitura que falha nao pode derrubar o replay: a tabela fica
            // vazia neste instante e a proxima tentativa acontece no tick
            // seguinte.
            return;
        };

        // O cache nao pode crescer sem fim numa gravacao de 24 h. Longe do
        // instante atual nao serve para nada, entao sai.
        if self.replay_processes.len() > 250 {
            self.replay_processes
                .retain(|k, _| k.abs_diff(idx) <= WINDOW * 4);
        }
        for slice in slices {
            let Some(i) = slice.get("index").and_then(|v| v.as_u64()) else {
                continue;
            };
            let procs: Vec<super::HistoryProcess> = slice
                .get("processes")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            self.replay_processes.insert(i as usize, procs);
        }
    }

    pub fn effective_index(&self) -> usize {
        let count = self.sample_count();
        if count == 0 {
            return 0;
        }
        match self.scrub_index {
            Some(idx) => idx.min(count - 1),
            None => count - 1,
        }
    }

    pub fn is_live(&self) -> bool {
        self.loaded_session_id.is_none()
            && (self.scrub_index.is_none()
                || self.effective_index() == self.samples.len().saturating_sub(1))
    }

    pub fn step(&mut self, delta: i32) {
        let count = self.sample_count();
        if count == 0 {
            return;
        }
        self.playing = false;
        let eff = self.effective_index();
        let target = eff as i64 + delta as i64;
        if target < 0 {
            self.scrub_index = Some(0);
        } else if target >= (count - 1) as i64 {
            if self.loaded_session_id.is_some() {
                self.scrub_index = Some(count - 1);
            } else {
                self.scrub_index = None;
            }
        } else {
            self.scrub_index = Some(target as usize);
        }
    }

    pub fn jump_step(&self) -> usize {
        match self.span {
            HistorySpan::Span2m => 10,
            HistorySpan::Span15m => 30,
            HistorySpan::Span1h => 60,
            HistorySpan::SpanAll => 300,
        }
    }

    pub fn jump(&mut self, direction: i32) {
        let step = self.jump_step() as i32 * (if direction < 0 { -1 } else { 1 });
        self.step(step);
    }

    pub fn toggle_playback(&mut self) {
        let count = self.sample_count();
        if count == 0 {
            return;
        }
        if self.playing {
            self.playing = false;
        } else {
            if self.is_live() && count > 0 {
                let span = self.span.seconds(count);
                self.scrub_index = Some(count.saturating_sub(span));
            }
            self.playing = true;
        }
    }

    pub fn advance_playback(&mut self) {
        let count = self.sample_count();
        if !self.playing || count == 0 {
            return;
        }
        let eff = self.effective_index();
        if eff + 1 >= count {
            if self.loaded_session_id.is_some() {
                self.scrub_index = Some(count - 1);
            } else {
                self.scrub_index = None;
            }
            self.playing = false;
        } else {
            self.scrub_index = Some(eff + 1);
        }
    }

    pub fn jump_to_live(&mut self) {
        self.loaded_session_id = None;
        self.loaded_session_title = None;
        self.loaded_samples.clear();
        self.scrub_index = None;
        self.playing = false;
    }
}

#[cfg(test)]
mod tests {
    use super::super::{HistorySample, HistoryState};
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("perfo-replay-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("cria o diretorio");
        dir
    }

    /// Escreve uma gravacao no formato real, com listas de processo.
    fn write_recording(dir: &std::path::Path, samples: usize) -> PathBuf {
        let mut body =
            String::from(r#"{"id":"rec-teste","filename":"rec-teste.json","date":"2026-12-15","#);
        body.push_str(r#""time":"16:00:00","duration_seconds":3,"duration_label":"3s","#);
        body.push_str(&format!(
            r#""metric_focus":"ALL","sample_count":{samples},"samples":["#
        ));
        for i in 0..samples {
            if i > 0 {
                body.push(',');
            }
            body.push_str(&format!(
                r#"{{"timestamp":"16:00:0{i}","cpu":{i},"mem":1,"io_mb":0,"gpu":0,"#
            ));
            body.push_str(&format!(
                r#""processes":[{{"pid":{i},"name":"proc{i}","cpu_percent":1.0}}]}}"#
            ));
        }
        body.push_str("]}");
        let path = dir.join("rec-teste.json");
        std::fs::write(&path, body).expect("escreve a gravacao");
        path
    }

    /// O replay nao pode carregar o arquivo inteiro. A serie fica em RAM sem as
    /// listas de processo, e elas chegam por janela do disco. Medido no
    /// caminho antigo: 3,65 GB de pico para um arquivo de 425 MB.
    #[test]
    fn replay_reads_process_lists_from_disk_instead_of_holding_them() {
        let dir = scratch("window");
        let path = write_recording(&dir, 5);

        let mut state = HistoryState {
            loaded_session_id: Some("rec-teste".to_string()),
            loaded_session_path: Some(path),
            // A serie reduzida e o que o replay carrega: sem top_procs.
            loaded_samples: (0..5)
                .map(|i| HistorySample {
                    timestamp: format!("16:00:0{i}"),
                    ..HistorySample::default()
                })
                .collect(),
            scrub_index: Some(2),
            ..HistoryState::default()
        };

        // Antes da janela chegar, a tabela fica VAZIA. Mostrar a lista de
        // outro instante seria pior que mostrar nada.
        assert!(
            state.processes_at(2).is_empty(),
            "sem a janela carregada a tabela deveria estar vazia"
        );

        state.ensure_replay_window();

        let procs = state.processes_at(2);
        assert_eq!(procs.len(), 1, "a janela nao trouxe a lista do instante 2");
        assert_eq!(procs[0].name, "proc2", "veio a lista do instante errado");

        // A janela traz os vizinhos junto, entao andar nela nao toca o disco.
        assert_eq!(state.processes_at(0)[0].name, "proc0");
        assert_eq!(state.processes_at(4)[0].name, "proc4");

        // E o que ficou em RAM continua sem as listas: elas moram no cache,
        // que e limitado, e nao na serie.
        assert!(
            state.loaded_samples.iter().all(|s| s.top_procs.is_empty()),
            "a serie carregada voltou a carregar processos, que e o peso todo"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Ao vivo nada mudou: a lista vem da propria amostra, nao do disco.
    #[test]
    fn live_mode_still_reads_the_processes_from_the_sample() {
        let mut state = HistoryState::default();
        let mut sample = HistorySample {
            timestamp: "16:00:00".to_string(),
            ..HistorySample::default()
        };
        sample.top_procs =
            serde_json::from_str(r#"[{"pid":7,"name":"vivo"}]"#).expect("processos de teste");
        state.samples.push_back(sample);

        assert_eq!(state.processes_at(0).len(), 1);
        assert_eq!(state.processes_at(0)[0].name, "vivo");

        // E sem sessao carregada o carregador de janela nao faz nada.
        state.ensure_replay_window();
        assert!(state.replay_processes.is_empty());
    }
}
