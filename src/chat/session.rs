use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SESSION_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolTrace {
    pub name: String,
    pub arguments: String,
    pub output: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TurnStep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    #[serde(default)]
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolTrace>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SessionEvent {
    Meta {
        title: String,
        persona: String,
        model: Option<String>,
        updated_ts: u64,
    },
    Message {
        role: String,
        content: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reasoning: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gen_tps: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_secs: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tokens: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tool_traces: Vec<ToolTrace>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        steps: Vec<TurnStep>,
        ts: u64,
    },
    Compact {
        covered_messages: usize,
        summary: String,
        ts: u64,
    },
    MemNotice {
        fact: String,
        ts: u64,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChatTurn {
    pub role: String,
    pub content: String,
    pub reasoning: Option<String>,
    pub gen_tps: Option<f64>,
    pub duration_secs: Option<f64>,
    pub tokens: Option<u32>,
    pub image: Option<String>,
    pub images: Vec<String>,
    pub tool_traces: Vec<ToolTrace>,
    pub steps: Vec<TurnStep>,
}

impl ChatTurn {
    pub fn effective_images(&self) -> Vec<String> {
        if !self.images.is_empty() {
            return self.images.clone();
        }
        self.image.iter().cloned().collect()
    }

    pub fn effective_steps(&self) -> Vec<TurnStep> {
        if !self.steps.is_empty() {
            return self.steps.clone();
        }
        if self.reasoning.is_none() && self.content.is_empty() && self.tool_traces.is_empty() {
            return Vec::new();
        }
        vec![TurnStep {
            reasoning: self.reasoning.clone(),
            content: self.content.clone(),
            tool_calls: self.tool_traces.clone(),
        }]
    }
}

#[derive(Debug, Clone)]
pub struct SessionSummary {
    pub id: String,
    pub path: PathBuf,
    pub title: String,
    pub message_count: usize,
    pub updated_ts: u64,
}

#[derive(Debug, Clone)]
pub struct Session {
    pub id: String,
    pub path: PathBuf,
    pub title: String,
    pub persona: String,
    pub model: Option<String>,
    pub updated_ts: u64,
    pub turns: Vec<ChatTurn>,
    pub last_compact: Option<(usize, String)>,
    pub mem_notices: Vec<(usize, String)>,
}

impl Session {
    pub fn create_new(sessions_dir: &Path, persona: &str, model: Option<&str>) -> io::Result<Self> {
        fs::create_dir_all(sessions_dir)?;
        let ts = now_secs();
        let seq = SESSION_SEQ.fetch_add(1, Ordering::Relaxed);
        let mut id = if seq == 0 {
            format!("s_{ts}")
        } else {
            format!("s_{ts}_{seq}")
        };
        let mut path = sessions_dir.join(format!("{id}.jsonl"));
        let mut extra = 1u32;
        while path.exists() {
            id = format!("s_{ts}_{seq}_{extra}");
            path = sessions_dir.join(format!("{id}.jsonl"));
            extra += 1;
        }
        Ok(Self {
            id: id.clone(),
            path,
            title: "Новый чат".to_string(),
            persona: persona.to_string(),
            model: model.map(str::to_string),
            updated_ts: ts,
            turns: Vec::new(),
            last_compact: None,
            mem_notices: Vec::new(),
        })
    }

    pub fn is_default_title(title: &str) -> bool {
        let t = title.trim();
        t.is_empty()
            || t == "Новый чат"
            || t == "Новая сессия"
            || t == "Сессия"
            || t.starts_with("Сессия ")
    }

    pub fn ensure_persisted(&mut self) -> io::Result<()> {
        if !self.path.exists() {
            self.updated_ts = now_secs();
            self.append_meta()?;
        }
        Ok(())
    }

    pub fn set_title(&mut self, title: &str) -> io::Result<()> {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        self.title = trimmed.to_string();
        self.updated_ts = now_secs();
        if self.path.exists() {
            self.append_meta()?;
        }
        Ok(())
    }

    pub fn update_title_on_disk(path: &Path, title: &str) -> io::Result<()> {
        if !path.exists() {
            return Ok(());
        }
        let mut s = Self::load(path)?;
        s.set_title(title)
    }

    pub fn truncate_to(&mut self, len: usize) -> io::Result<()> {
        let clamped = len.min(self.turns.len());
        self.turns.truncate(clamped);
        if let Some((covered, _)) = self.last_compact
            && covered > self.turns.len()
        {
            self.last_compact = None;
        }
        self.mem_notices.retain(|(idx, _)| *idx <= self.turns.len());
        self.updated_ts = now_secs();
        if self.path.exists() {
            self.rewrite()?;
        }
        Ok(())
    }

    pub fn edit_turn_content(&mut self, idx: usize, new_content: String) -> io::Result<()> {
        let Some(turn) = self.turns.get_mut(idx) else {
            return Ok(());
        };
        turn.content = new_content.clone();
        if turn.role != "user" {
            if turn.steps.is_empty() {
                // effective_steps() will synthesize from turn.content
            } else if turn.steps.len() == 1 {
                turn.steps[0].content = new_content;
            } else {
                // Replace steps with a single clean step preserving reasoning and tool_traces
                turn.steps = vec![TurnStep {
                    reasoning: turn.reasoning.clone(),
                    content: new_content,
                    tool_calls: turn.tool_traces.clone(),
                }];
            }
        }
        self.updated_ts = now_secs();
        if self.path.exists() {
            self.rewrite()?;
        }
        Ok(())
    }

    pub fn rewrite(&self) -> io::Result<()> {
        if let Some(p) = self.path.parent() {
            fs::create_dir_all(p)?;
        }
        let mut buf = String::new();
        let meta = SessionEvent::Meta {
            title: self.title.clone(),
            persona: self.persona.clone(),
            model: self.model.clone(),
            updated_ts: self.updated_ts,
        };
        buf.push_str(
            &serde_json::to_string(&meta).map_err(|e| io::Error::other(e.to_string()))?,
        );
        buf.push('\n');

        let ts = self.updated_ts;
        for (i, turn) in self.turns.iter().enumerate() {
            for (notice_idx, fact) in &self.mem_notices {
                if *notice_idx == i {
                    let ev = SessionEvent::MemNotice {
                        fact: fact.clone(),
                        ts,
                    };
                    buf.push_str(
                        &serde_json::to_string(&ev)
                            .map_err(|e| io::Error::other(e.to_string()))?,
                    );
                    buf.push('\n');
                }
            }
            let ev = SessionEvent::Message {
                role: turn.role.clone(),
                content: turn.content.clone(),
                reasoning: turn.reasoning.clone(),
                gen_tps: turn.gen_tps,
                duration_secs: turn.duration_secs,
                tokens: turn.tokens,
                image: turn.image.clone(),
                images: turn.images.clone(),
                tool_traces: turn.tool_traces.clone(),
                steps: turn.steps.clone(),
                ts,
            };
            buf.push_str(
                &serde_json::to_string(&ev).map_err(|e| io::Error::other(e.to_string()))?,
            );
            buf.push('\n');
        }

        for (notice_idx, fact) in &self.mem_notices {
            if *notice_idx >= self.turns.len() {
                let ev = SessionEvent::MemNotice {
                    fact: fact.clone(),
                    ts,
                };
                buf.push_str(
                    &serde_json::to_string(&ev).map_err(|e| io::Error::other(e.to_string()))?,
                );
                buf.push('\n');
            }
        }

        if let Some((covered_messages, ref summary)) = self.last_compact {
            let ev = SessionEvent::Compact {
                covered_messages,
                summary: summary.clone(),
                ts,
            };
            buf.push_str(
                &serde_json::to_string(&ev).map_err(|e| io::Error::other(e.to_string()))?,
            );
            buf.push('\n');
        }

        let tmp_path = self.path.with_extension("jsonl.tmp");
        fs::write(&tmp_path, buf.as_bytes())?;
        // On Windows fs::rename fails if destination exists; fall back to direct write.
        if fs::rename(&tmp_path, &self.path).is_err() {
            fs::write(&self.path, buf.as_bytes())?;
            let _ = fs::remove_file(&tmp_path);
        }
        Ok(())
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        let id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("session")
            .to_string();
        let f = fs::File::open(path)?;
        let mut s = Self {
            id: id.clone(),
            path: path.to_path_buf(),
            title: id,
            persona: "default".to_string(),
            model: None,
            updated_ts: 0,
            turns: Vec::new(),
            last_compact: None,
            mem_notices: Vec::new(),
        };

        for line in BufReader::new(f).lines().map_while(Result::ok) {
            let Ok(ev) = serde_json::from_str::<SessionEvent>(line.trim()) else {
                continue;
            };
            match ev {
                SessionEvent::Meta {
                    title,
                    persona,
                    model,
                    updated_ts,
                } => {
                    s.title = title;
                    s.persona = persona;
                    s.model = model;
                    s.updated_ts = updated_ts;
                }
                SessionEvent::Message {
                    role,
                    content,
                    reasoning,
                    gen_tps,
                    duration_secs,
                    tokens,
                    image,
                    images,
                    tool_traces,
                    steps,
                    ts,
                } => {
                    s.updated_ts = s.updated_ts.max(ts);
                    if s.turns.is_empty() && role == "user" && Self::is_default_title(&s.title)
                    {
                        s.title = auto_title(&content);
                    }
                    s.turns.push(ChatTurn {
                        role,
                        content,
                        reasoning,
                        gen_tps,
                        duration_secs,
                        tokens,
                        image,
                        images,
                        tool_traces,
                        steps,
                    });
                }
                SessionEvent::Compact {
                    covered_messages,
                    summary,
                    ts,
                } => {
                    s.updated_ts = s.updated_ts.max(ts);
                    s.last_compact = Some((covered_messages, summary));
                }
                SessionEvent::MemNotice { fact, ts } => {
                    s.updated_ts = s.updated_ts.max(ts);
                    s.mem_notices.push((s.turns.len(), fact));
                }
            }
        }
        Ok(s)
    }

    #[allow(dead_code)]
    pub fn append_turn(
        &mut self,
        role: &str,
        content: &str,
        reasoning: Option<String>,
        gen_tps: Option<f64>,
        duration_secs: Option<f64>,
        image: Option<String>,
    ) -> io::Result<()> {
        self.append_turn_with_tools(ChatTurn {
            role: role.to_string(),
            content: content.to_string(),
            reasoning,
            gen_tps,
            duration_secs,
            tokens: None,
            image,
            images: Vec::new(),
            tool_traces: Vec::new(),
            steps: Vec::new(),
        })
    }

    pub fn append_turn_with_tools(&mut self, turn: ChatTurn) -> io::Result<()> {
        let ts = now_secs();
        let is_first = self.turns.is_empty();
        let auto_ren = is_first && turn.role == "user" && Self::is_default_title(&self.title);
        if auto_ren {
            self.title = auto_title(&turn.content);
        }
        self.updated_ts = ts;
        if is_first && !self.path.exists() {
            self.append_meta()?;
        }
        self.append_event(&SessionEvent::Message {
            role: turn.role.clone(),
            content: turn.content.clone(),
            reasoning: turn.reasoning.clone(),
            gen_tps: turn.gen_tps,
            duration_secs: turn.duration_secs,
            tokens: turn.tokens,
            image: turn.image.clone(),
            images: turn.images.clone(),
            tool_traces: turn.tool_traces.clone(),
            steps: turn.steps.clone(),
            ts,
        })?;
        self.turns.push(turn);
        if auto_ren {
            self.append_meta()?;
        }
        Ok(())
    }

    pub fn append_compact(&mut self, covered_messages: usize, summary: String) -> io::Result<()> {
        let ts = now_secs();
        self.updated_ts = ts;
        self.last_compact = Some((covered_messages, summary.clone()));
        self.append_event(&SessionEvent::Compact {
            covered_messages,
            summary,
            ts,
        })
    }

    /// Appends a compaction checkpoint directly to a session JSONL file on disk
    /// (used when a background compaction finishes after the user switched sessions).
    pub fn append_compact_on_disk(
        path: &Path,
        covered_messages: usize,
        summary: String,
    ) -> io::Result<()> {
        let ts = now_secs();
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        let line = serde_json::to_string(&SessionEvent::Compact {
            covered_messages,
            summary,
            ts,
        })
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        writeln!(file, "{line}")?;
        Ok(())
    }

    /// Prepares `(covered_messages, previous_summary, transcript)` for compacting
    /// older turns while keeping the most recent `keep_recent_turns` raw.
    pub fn build_compaction_payload(
        &self,
        keep_recent_turns: usize,
        max_transcript_chars: usize,
    ) -> Option<(usize, Option<String>, String)> {
        let start_idx = self
            .last_compact
            .as_ref()
            .map(|(cov, _)| (*cov).min(self.turns.len()))
            .unwrap_or(0);
        let uncompacted = self.turns.len().saturating_sub(start_idx);
        if uncompacted <= keep_recent_turns + 1 {
            return None;
        }
        let end_idx = self.turns.len().saturating_sub(keep_recent_turns);
        if end_idx <= start_idx {
            return None;
        }

        let mut transcript = String::new();
        for turn in &self.turns[start_idx..end_idx] {
            if turn.content.starts_with("Ошибка генерации:") {
                continue;
            }
            let role = if turn.role == "user" { "User" } else { "Assistant" };
            transcript.push_str(&format!("### {role}\n"));
            if !turn.tool_traces.is_empty() {
                for tr in &turn.tool_traces {
                    let s = crate::tools::format_tool_summary(&tr.name, &tr.arguments);
                    let first = tr.output.lines().next().unwrap_or("done").trim();
                    let preview: String = first.chars().take(120).collect();
                    transcript.push_str(&format!("- Tool: {s} => {preview}\n"));
                }
            }
            let body: String = turn.content.chars().take(1600).collect();
            transcript.push_str(&body);
            if turn.content.chars().count() > 1600 {
                transcript.push_str(" ... [truncated]");
            }
            transcript.push_str("\n\n");
            if transcript.chars().count() >= max_transcript_chars {
                transcript.push_str("... [earlier turns trimmed for summarization]\n");
                break;
            }
        }

        if transcript.trim().is_empty() {
            return None;
        }
        let prev_summary = self.last_compact.as_ref().map(|(_, s)| s.clone());
        Some((end_idx, prev_summary, transcript))
    }

    #[allow(dead_code)]
    pub fn append_mem_notice(&mut self, fact: &str) -> io::Result<()> {
        let ts = now_secs();
        self.updated_ts = ts;
        self.mem_notices.push((self.turns.len(), fact.to_string()));
        self.append_event(&SessionEvent::MemNotice {
            fact: fact.to_string(),
            ts,
        })
    }

    pub fn set_persona(&mut self, persona: &str) -> io::Result<()> {
        self.persona = persona.to_string();
        self.updated_ts = now_secs();
        if self.path.exists() {
            self.append_meta()?;
        }
        Ok(())
    }

    fn append_meta(&self) -> io::Result<()> {
        self.append_event(&SessionEvent::Meta {
            title: self.title.clone(),
            persona: self.persona.clone(),
            model: self.model.clone(),
            updated_ts: self.updated_ts,
        })
    }

    fn append_event(&self, ev: &SessionEvent) -> io::Result<()> {
        if let Some(p) = self.path.parent() {
            fs::create_dir_all(p)?;
        }
        let line = serde_json::to_string(ev).map_err(|e| io::Error::other(e.to_string()))?;
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        writeln!(f, "{line}")
    }
}

pub fn list_sessions(sessions_dir: &Path) -> io::Result<Vec<SessionSummary>> {
    if !sessions_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(sessions_dir)?.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("jsonl")
            && let Ok(s) = Session::load(&path)
        {
            out.push(SessionSummary {
                id: s.id,
                path: s.path,
                title: s.title,
                message_count: s.turns.len(),
                updated_ts: s.updated_ts,
            });
        }
    }
    out.sort_by_key(|a| Reverse(a.updated_ts));
    Ok(out)
}

fn auto_title(first_msg: &str) -> String {
    let single = first_msg.lines().next().unwrap_or("").trim();
    let chars: Vec<char> = single.chars().collect();
    if chars.len() > 42 {
        format!("{}...", chars[..42].iter().collect::<String>())
    } else if single.is_empty() {
        "Новая сессия".to_string()
    } else {
        single.to_string()
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("snarta_session_test_{tag}_{nanos}"));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn session_truncate_edit_and_title_persist() {
        let dir = make_temp_dir("rewrite");
        let mut s = Session::create_new(&dir, "default", Some("m.gguf")).unwrap();
        assert!(Session::is_default_title(&s.title));
        s.ensure_persisted().unwrap();
        assert!(s.path.exists());

        s.append_turn("user", "First question", None, None, None, None)
            .unwrap();
        s.append_turn("assistant", "First answer", None, None, None, None)
            .unwrap();
        s.append_turn("user", "Second question", None, None, None, None)
            .unwrap();
        s.append_turn("assistant", "Second answer", None, None, None, None)
            .unwrap();

        s.set_title("Custom Chat Title").unwrap();
        s.edit_turn_content(1, "Edited first answer".to_string())
            .unwrap();
        s.truncate_to(2).unwrap();

        let reloaded = Session::load(&s.path).unwrap();
        assert_eq!(reloaded.title, "Custom Chat Title");
        assert_eq!(reloaded.turns.len(), 2);
        assert_eq!(reloaded.turns[0].content, "First question");
        assert_eq!(reloaded.turns[1].content, "Edited first answer");

        Session::update_title_on_disk(&s.path, "Updated On Disk").unwrap();
        let reloaded2 = Session::load(&s.path).unwrap();
        assert_eq!(reloaded2.title, "Updated On Disk");

        let _ = fs::remove_dir_all(&dir);
    }
}
