use crate::{Command, files};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};
use wry::DragDropEvent;

// The webview resolves the destination from the pointer position. Local paths
// come exclusively from Windows and are never accepted over the JS bridge.
#[derive(Default)]
pub struct Drops {
    next: u64,
    pending: HashMap<u64, (Instant, Vec<PathBuf>)>,
}

impl Drops {
    pub fn event(&mut self, event: DragDropEvent) -> Value {
        match event {
            DragDropEvent::Enter { paths, position } => {
                json!({"phase":"enter","point":position,"count":paths.len()})
            }
            DragDropEvent::Over { position } => json!({"phase":"over","point":position}),
            DragDropEvent::Drop { paths, position } => {
                self.pending
                    .retain(|_, (time, _)| time.elapsed() < Duration::from_secs(10));
                self.next += 1;
                let token = self.next;
                let count = paths.len();
                self.pending.insert(token, (Instant::now(), paths));
                json!({"phase":"drop","point":position,"count":count,"token":token})
            }
            _ => json!({"phase":"leave"}),
        }
    }

    pub fn resolve(&mut self, cmd: Command) -> anyhow::Result<Option<Command>> {
        let Command::FileDrop {
            token,
            path,
            current,
        } = cmd
        else {
            return Ok(Some(cmd));
        };
        let pending = self.pending.remove(&token);
        let Some(path) = path else { return Ok(None) };
        let Some((time, sources)) = pending else {
            anyhow::bail!("拖放已失效，请重新拖入文件")
        };
        anyhow::ensure!(
            time.elapsed() < Duration::from_secs(10) && !sources.is_empty(),
            "未收到有效文件，请从资源管理器重新拖入"
        );
        Ok(Some(Command::Files {
            request: files::Request::Dropped {
                path,
                current,
                sources,
            },
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_native_paths_once() {
        let mut state = Drops::default();
        let source = PathBuf::from(r"C:\local\报告.txt");
        let value = state.event(DragDropEvent::Drop {
            paths: vec![source.clone()],
            position: (320, 480),
        });
        assert_eq!(value["point"], json!([320, 480]));
        assert!(!value.to_string().contains("报告"));
        let cmd = || {
            serde_json::from_value(json!({"op":"fileDrop","token":value["token"],"current":"/","path":"/dest","sources":["unexpected.txt"]})).unwrap()
        };
        let Some(Command::Files {
            request: files::Request::Dropped { sources, path, .. },
        }) = state.resolve(cmd()).unwrap()
        else {
            panic!()
        };
        assert_eq!(sources, vec![source]);
        assert_eq!(path, "/dest");
        assert!(state.resolve(cmd()).is_err());
        assert!(serde_json::from_value::<files::Request>(json!({"action":"dropped","sources":["unexpected.txt"],"path":"/dest","current":"/"})).is_err());
    }
}
